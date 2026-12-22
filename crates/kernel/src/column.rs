use std::any::Any;
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::component::Component;
use crate::id::EntityId;

/// Which contents a column (or a world's list of entities) holds, as a number: equal stamps mean
/// equal contents, wherever they were read (any world of this process, any thread).
///
/// Every change to what is stored ([`Stamp::changed`], called by every mutating path of
/// [`Column`] and [`Entities`]) clears it, and the next read takes a
/// number never handed out before from one process-wide counter. A copy keeps its source's stamp:
/// it holds the same contents until either side changes, which clears that side's own. So a
/// stamp can be kept (a server's cached view of a column, a client's prediction of one) and
/// compared later: still equal, nothing has changed. The converse does not hold: a value written
/// back unchanged (`get_mut` without a write) changes the stamp, which costs a recomputation,
/// never a wrong answer. The writes that compare first ([`Column::amend`], `World::put`,
/// `World::join_amend`) leave it where the bytes came out the same.
///
/// Stamps are not state: no snapshot, hash or document holds them, and two runs of the same
/// inputs give different ones.
pub(crate) struct Stamp(AtomicU64);

/// The next stamp handed out (0 means "changed, not read since").
static NEXT_STAMP: AtomicU64 = AtomicU64::new(1);

impl Stamp {
    /// The contents are about to change.
    #[inline]
    pub(crate) fn changed(&mut self) {
        *self.0.get_mut() = 0;
    }

    /// The stamp of the contents as they are (never 0).
    #[inline]
    pub(crate) fn get(&self) -> u64 {
        let stamp = self.0.load(Ordering::Relaxed);
        if stamp != 0 {
            return stamp;
        }
        let fresh = NEXT_STAMP.fetch_add(1, Ordering::Relaxed);
        // Two readers on two threads at once: one number wins and both report it.
        match self.0.compare_exchange(0, fresh, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => fresh,
            Err(won) => won,
        }
    }
}

impl Default for Stamp {
    fn default() -> Self {
        Stamp(AtomicU64::new(0))
    }
}

impl Clone for Stamp {
    fn clone(&self) -> Self {
        Stamp(AtomicU64::new(self.get()))
    }
}

/// The [`Stamp`] of a column's contents (or of a world's list of entities) and, once one was
/// taken, a digest of those contents: what [`World::state_hash`](crate::World::state_hash) is
/// made of, so that it costs the columns changed since the last one rather than the world.
///
/// The digest is kept with the stamp it was taken at and is the contents' only while the stamp
/// is still that one: nothing here has to forget it when the contents change (the mutating paths
/// stay as they are, clearing the stamp), and a digest outlives exactly the contents it is of.
/// A copy takes both, so a fork or a prediction rebuilt from a world hashes without reading what
/// the world already digested.
///
/// Shared between threads like the stamp: a digest is a function of the contents, which cannot
/// change while anything reads them, so readers racing to take one all write the same value.
/// Not state, as stamps are not: only the digest's value, which the contents alone decide, ever
/// reaches a hash.
#[derive(Default)]
pub(crate) struct Stamped {
    stamp: Stamp,
    /// The stamp `digest` was taken at (0: none taken). Written after `digest`, read before it.
    digest_at: AtomicU64,
    digest: [AtomicU64; 2],
}

impl Stamped {
    /// The contents are about to change.
    #[inline]
    pub(crate) fn changed(&mut self) {
        self.stamp.changed();
    }

    /// The stamp of the contents as they are (never 0).
    #[inline]
    pub(crate) fn get(&self) -> u64 {
        self.stamp.get()
    }

    /// The digest of the contents as they are: the one kept if it was taken at this stamp,
    /// else `compute`'s, kept from now on.
    #[inline]
    pub(crate) fn digest(&self, compute: impl FnOnce() -> u128) -> u128 {
        let stamp = self.stamp.get();
        if let Some(kept) = self.kept(stamp) {
            return kept;
        }
        let digest = compute();
        // Whoever reads `digest_at` as this stamp reads these two after it: whichever thread
        // wrote them, they are this digest.
        self.digest[0].store(digest as u64, Ordering::Relaxed);
        self.digest[1].store((digest >> 64) as u64, Ordering::Relaxed);
        self.digest_at.store(stamp, Ordering::Release);
        digest
    }

    /// The digest taken at `stamp` (the contents' own, now), if one was.
    #[inline]
    fn kept(&self, stamp: u64) -> Option<u128> {
        (self.digest_at.load(Ordering::Acquire) == stamp).then(|| {
            self.digest[0].load(Ordering::Relaxed) as u128 | (self.digest[1].load(Ordering::Relaxed) as u128) << 64
        })
    }
}

impl Clone for Stamped {
    /// The same stamp, and the digest if one was taken at it.
    fn clone(&self) -> Self {
        let stamp = self.stamp.get();
        let (digest_at, digest) = match self.kept(stamp) {
            Some(digest) => (stamp, digest),
            None => (if crate::fault!("kernel.clone_takes_digest_never_taken") { stamp } else { 0 }, 0),
        };
        Stamped {
            stamp: Stamp(AtomicU64::new(stamp)),
            digest_at: AtomicU64::new(digest_at),
            digest: [AtomicU64::new(digest as u64), AtomicU64::new((digest >> 64) as u64)],
        }
    }
}

/// Physical entity rows. New components append; ordered views are produced at read boundaries.
/// A sparse direct index avoids searching irregular membership. Its small contiguous window
/// handles locally allocated IDs; distant partitions use bounded pages instead of a huge array.
#[derive(Default)]
pub(crate) struct RowIndex {
    first: u64,
    slots: Vec<u32>,
    pages: BTreeMap<u64, Box<[u32; 256]>>,
}

impl Clone for RowIndex {
    fn clone(&self) -> Self {
        RowIndex { first: self.first, slots: self.slots.clone(), pages: self.pages.clone() }
    }

    /// A copy into the storage already here.
    fn clone_from(&mut self, source: &Self) {
        self.first = source.first;
        self.slots.clone_from(&source.slots);
        self.pages.clone_from(&source.pages);
    }
}

impl RowIndex {
    fn new(ids: &[EntityId]) -> Self {
        let first = ids.iter().map(|id| id.0).min().unwrap_or(0);
        let mut index = Self { first, ..Default::default() };
        for (row, &id) in ids.iter().enumerate() {
            index.set(id, row + 1);
        }
        index
    }

    #[inline]
    pub(crate) fn get(&self, id: EntityId) -> Option<usize> {
        let offset = id.0.wrapping_sub(self.first);
        let value = if offset < self.slots.len() as u64 {
            self.slots[offset as usize]
        } else {
            self.pages.get(&(id.0 >> 8)).map_or(0, |page| page[(id.0 & 255) as usize])
        };
        value.checked_sub(1).map(|row| row as usize)
    }

    fn set(&mut self, id: EntityId, value: usize) {
        let value = u32::try_from(value).expect("component row fits u32");
        let offset = id.0.wrapping_sub(self.first);
        // Keep the direct window bounded even after restoring IDs near the 48-bit limit.
        if offset < 1_048_576 {
            let row = offset as usize;
            if self.slots.len() <= row {
                self.slots.resize((row + 1).next_power_of_two(), 0);
            }
            self.slots[row] = value;
        } else if value != 0 {
            self.pages.entry(id.0 >> 8).or_insert_with(|| Box::new([0; 256]))[(id.0 & 255) as usize] = value;
        } else if let Some(page) = self.pages.get_mut(&(id.0 >> 8)) {
            page[(id.0 & 255) as usize] = 0;
        }
    }
}

/// Rows are identified by their `layout`, a [`Stamp`] of the ids, the rows gone and their order
/// (so of everything else here, which follows from them): every change to them replaces it, a
/// copy keeps it. Equal layouts are the same rows, wherever they are read: what a cached plan of
/// rows (`crate::query::JoinCache`) is checked by.
#[derive(Default)]
pub(crate) struct Rows {
    pub(crate) ids: Vec<EntityId>,
    /// One bit per row: removed, not yet compacted. Empty when nothing is gone.
    gone: Vec<u64>,
    /// How many rows are gone.
    dead: usize,
    /// `(rows - 1) / (last - first)`: turns an id into a guess at its row.
    scale: f64,
    sorted: bool,
    index: OnceLock<Box<RowIndex>>,
    layout: Stamp,
}

impl Clone for Rows {
    fn clone(&self) -> Self {
        Rows {
            ids: self.ids.clone(),
            gone: self.gone.clone(),
            dead: self.dead,
            scale: self.scale,
            sorted: self.sorted,
            index: self.index.clone(),
            layout: self.layout.clone(),
        }
    }

    /// The same rows, the index too if `source` has one, with `source`'s layout, copied into the
    /// storage already here.
    fn clone_from(&mut self, source: &Self) {
        self.ids.clone_from(&source.ids);
        self.gone.clone_from(&source.gone);
        self.dead = source.dead;
        self.scale = source.scale;
        self.sorted = source.sorted;
        match (self.index.get_mut(), source.index.get()) {
            (Some(mine), Some(theirs)) => (**mine).clone_from(theirs),
            (None, Some(theirs)) => self.index = OnceLock::from(theirs.clone()),
            (_, None) => drop(self.index.take()),
        }
        self.layout = source.layout.clone();
    }
}

impl Rows {
    pub(crate) fn from_sorted(ids: Vec<EntityId>) -> Rows {
        let mut rows = Rows { ids, sorted: true, ..Default::default() };
        rows.rescale();
        rows
    }

    /// Rows that are not gone.
    pub(crate) fn len(&self) -> usize {
        self.ids.len() - self.dead
    }

    /// Whether any row is gone (so whole-slice fast paths do not apply).
    pub(crate) fn dirty(&self) -> bool {
        self.dead > 0
    }

    pub(crate) fn is_gone(&self, row: usize) -> bool {
        self.dead > 0 && self.gone.get(row / 64).is_some_and(|w| w & (1 << (row % 64)) != 0)
    }

    fn rescale(&mut self) {
        let n = self.ids.len();
        self.scale = match (self.ids.first(), self.ids.last()) {
            (Some(first), Some(last)) if n > 1 && last.0 > first.0 => (n - 1) as f64 / (last.0 - first.0) as f64,
            _ => 0.0,
        };
    }

    pub(crate) fn index(&self) -> &RowIndex {
        self.index.get_or_init(|| Box::new(RowIndex::new(&self.ids)))
    }

    pub(crate) fn sorted(&self) -> bool {
        self.sorted
    }

    pub(crate) fn layout(&self) -> u64 {
        self.layout.get()
    }

    #[inline]
    fn locate(&self, id: EntityId) -> Option<usize> {
        let &last = self.ids.last()?;
        // Newly spawned entities are checked for liveness before each component insertion.
        if id == last {
            return Some(self.ids.len() - 1);
        }
        if self.sorted {
            let first = self.ids[0];
            if id < first || id > last {
                return None;
            }
            if last.0 - first.0 == (self.ids.len() - 1) as u64 {
                return Some((id.0 - first.0) as usize);
            }
        }
        self.index.get_or_init(|| Box::new(RowIndex::new(&self.ids))).get(id)
    }

    /// Where `id` is (`Ok`, gone or not) or would go (`Err`), like `binary_search`.
    #[inline]
    pub(crate) fn find(&self, id: EntityId) -> Result<usize, usize> {
        let ids = &self.ids;
        let n = ids.len();
        let (Some(first), Some(last)) = (ids.first(), ids.last()) else { return Err(0) };
        if id.0 >= last.0 {
            return if id.0 == last.0 { Ok(n - 1) } else { Err(n) };
        }
        if id.0 <= first.0 {
            return if id.0 == first.0 { Ok(0) } else { Err(0) };
        }
        // first < id < last, so n ≥ 2. With no gap between first and last the row is exact.
        if last.0 - first.0 == (n - 1) as u64 {
            return Ok((id.0 - first.0) as usize);
        }
        let guess = (((id.0 - first.0) as f64 * self.scale) as usize).min(n - 1);
        let at = ids[guess].0;
        if at == id.0 {
            return Ok(guess);
        }
        if at < id.0 {
            // Gallop right: the answer is in (guess, n - 1].
            let (mut lo, mut step) = (guess + 1, 1);
            let mut hi = lo;
            while hi < n - 1 && ids[hi].0 < id.0 {
                lo = hi + 1;
                hi = (hi + step).min(n - 1);
                step *= 2;
            }
            search(ids, lo, hi + 1, id)
        } else {
            // Gallop left: the answer is in [1, guess).
            let (mut hi, mut step) = (guess, 1);
            let mut lo = hi.saturating_sub(1);
            while lo > 0 && ids[lo].0 > id.0 {
                hi = lo;
                lo = lo.saturating_sub(step);
                step *= 2;
            }
            search(ids, lo, hi, id)
        }
    }

    /// The row of `id` if it is there and not gone.
    #[inline]
    pub(crate) fn position(&self, id: EntityId) -> Option<usize> {
        if self.ids.last() == Some(&id) {
            let row = self.ids.len() - 1;
            return (!self.is_gone(row)).then_some(row);
        }
        // A single point access should not construct a sparse index over a changing column.
        // Prepared lookups build it explicitly; unordered insertion already needs one.
        let row = if self.sorted && self.index.get().is_none() { self.find(id).ok() } else { self.locate(id) };
        row.filter(|&row| !self.is_gone(row))
    }

    /// Mark `row` gone. Returns true when it is time to compact.
    fn kill(&mut self, row: usize) -> bool {
        self.layout.changed();
        if self.gone.is_empty() {
            self.gone.resize(self.ids.len().div_ceil(64), 0);
        }
        self.gone[row / 64] |= 1 << (row % 64);
        self.dead += 1;
        self.dead * 2 > self.ids.len()
    }

    /// Merge two sorted lists. Keep row numbers stable until the end so we only have to
    /// compact the payload and index once. As with `kill`, return whether to compact.
    fn kill_sorted(&mut self, ids: &[EntityId]) -> bool {
        let mut compact = false;
        let mut next = 0;
        for row in 0..self.ids.len() {
            let id = self.ids[row];
            while next < ids.len() && ids[next] < id {
                next += 1;
            }
            if next == ids.len() {
                break;
            }
            if ids[next] == id && !self.is_gone(row) {
                compact = self.kill(row);
            }
        }
        compact
    }

    fn revive(&mut self, row: usize) {
        self.layout.changed();
        self.gone[row / 64] &= !(1 << (row % 64));
        self.dead -= 1;
        if self.dead == 0 {
            self.gone.clear();
        }
    }

    #[inline]
    fn push(&mut self, id: EntityId) {
        self.layout.changed();
        self.sorted = self.ids.last().is_none_or(|last| *last < id) && (self.ids.is_empty() || self.sorted);
        if let Some(index) = self.index.get_mut() {
            index.set(id, self.ids.len() + 1);
        }
        self.ids.push(id);
        if self.dead > 0 && self.gone.len() * 64 < self.ids.len() {
            self.gone.push(0);
        }
        self.rescale();
    }

    /// Insert `id` at `row`; nothing may be gone.
    fn insert(&mut self, row: usize, id: EntityId) {
        debug_assert_eq!(self.dead, 0);
        self.layout.changed();
        self.index.take();
        self.ids.insert(row, id);
        self.rescale();
    }

    /// Remove the last row (never gone).
    #[inline]
    fn pop(&mut self) {
        self.layout.changed();
        if let Some(id) = self.ids.pop() {
            if let Some(index) = self.index.get_mut() {
                index.set(id, 0);
            }
        }
        if self.dead > 0 {
            self.gone.truncate(self.ids.len().div_ceil(64));
        }
        self.rescale();
    }

    /// Drop the gone rows, keeping order; `keep(from, to)` moves the row's payload alongside.
    /// Rows before the first gone one stay where they are, untouched; after it, whole blocks of
    /// 64 rows with nothing gone move without testing each.
    fn compact(&mut self, mut keep: impl FnMut(usize, usize)) {
        if self.dead == 0 {
            return;
        }
        self.layout.changed();
        if let Some(index) = self.index.get_mut() {
            for (word, &gone) in self.gone.iter().enumerate() {
                let mut bits = gone;
                while bits != 0 {
                    let row = word * 64 + bits.trailing_zeros() as usize;
                    index.set(self.ids[row], 0);
                    bits &= bits - 1;
                }
            }
        }
        let n = self.ids.len();
        let first_word = self.gone.iter().position(|&w| w != 0).unwrap_or(self.gone.len());
        let mut from = (first_word * 64 + self.gone.get(first_word).map_or(64, |w| w.trailing_zeros() as usize)).min(n);
        let mut to = from;
        while from < n {
            let word = self.gone[from / 64] >> (from % 64);
            if word == 0 {
                // The rest of this block is alive.
                let end = ((from / 64 + 1) * 64).min(n);
                for f in from..end {
                    self.ids[to] = self.ids[f];
                    if let Some(index) = self.index.get_mut() {
                        index.set(self.ids[to], to + 1);
                    }
                    keep(f, to);
                    to += 1;
                }
                from = end;
            } else {
                let alive = word.trailing_zeros() as usize;
                for f in from..from + alive {
                    self.ids[to] = self.ids[f];
                    if let Some(index) = self.index.get_mut() {
                        index.set(self.ids[to], to + 1);
                    }
                    keep(f, to);
                    to += 1;
                }
                from += alive + 1;
            }
        }
        self.ids.truncate(to);
        self.gone.clear();
        self.dead = 0;
        self.rescale();
    }

    /// Ids of the rows that are not gone, in order.
    pub(crate) fn alive(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.ids.iter().enumerate().filter(|&(row, _)| !self.is_gone(row)).map(|(_, &id)| id)
    }
}

/// Binary search of `ids[lo..hi]` for `id`, answering in rows of all of `ids`.
#[inline]
fn search(ids: &[EntityId], lo: usize, hi: usize, id: EntityId) -> Result<usize, usize> {
    match ids[lo..hi].binary_search(&id) {
        Ok(i) => Ok(lo + i),
        Err(i) => Err(lo + i),
    }
}

/// The world's live entities: [`Rows`] without a payload, and the [`Stamp`] of the list (with
/// its digest: [`Stamped`]).
#[derive(Default)]
pub(crate) struct Entities {
    rows: Rows,
    stamp: Stamped,
}

impl Clone for Entities {
    fn clone(&self) -> Self {
        Entities { rows: self.rows.clone(), stamp: self.stamp.clone() }
    }

    /// A copy into the storage already here; nothing is touched when the stamps are the same
    /// (the same list).
    fn clone_from(&mut self, source: &Self) {
        if self.stamp.get() != source.stamp.get() {
            self.rows.clone_from(&source.rows);
            self.stamp = source.stamp.clone();
        }
    }
}

impl Entities {
    pub(crate) fn from_sorted(ids: Vec<EntityId>) -> Entities {
        Entities { rows: Rows::from_sorted(ids), stamp: Stamped::default() }
    }

    pub(crate) fn rows(&self) -> &Rows {
        &self.rows
    }

    pub(crate) fn stamp(&self) -> u64 {
        self.stamp.get()
    }

    /// The stamp of the list with the digest kept of it.
    pub(crate) fn stamped(&self) -> &Stamped {
        &self.stamp
    }

    pub(crate) fn contains(&self, id: EntityId) -> bool {
        self.rows.position(id).is_some()
    }

    /// Add a new id, larger than any before it in this partition (or anywhere, when restoring).
    pub(crate) fn add(&mut self, id: EntityId) {
        self.stamp.changed();
        match self.rows.find(id) {
            Ok(row) if self.rows.is_gone(row) => self.rows.revive(row),
            Ok(_) => unreachable!("entity ids are never reused"),
            Err(row) if row == self.rows.ids.len() => self.rows.push(id),
            Err(_) => {
                self.rows.compact(|_, _| {});
                let row = self.rows.find(id).expect_err("not there");
                self.rows.insert(row, id);
            }
        }
    }

    /// Remove `id`; false if it was not alive.
    pub(crate) fn remove(&mut self, id: EntityId) -> bool {
        let Some(row) = self.rows.position(id) else { return false };
        self.stamp.changed();
        if row + 1 == self.rows.ids.len() {
            self.rows.pop();
        } else if self.rows.kill(row) {
            self.rows.compact(|_, _| {});
        }
        true
    }

    /// Replace the list with `ids` (sorted, unique), reusing its storage.
    pub(crate) fn load(&mut self, ids: impl Iterator<Item = EntityId>) {
        self.stamp.changed();
        let mut sorted = std::mem::take(&mut self.rows.ids);
        sorted.clear();
        sorted.extend(ids);
        self.rows = Rows::from_sorted(sorted);
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.rows.alive()
    }

    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }
}

/// Appendable storage for one component type. Lookups use physical rows; iteration and encoding
/// use a lazy canonical view. Ordered appends need no copy. Out-of-order insertion never shifts
/// payloads; its ordered view is invalidated on writes and adopted by mutable iteration.
///
/// Rows and values are private to this module so that every change goes through a method here,
/// and each of those that can change what is stored clears the column's [`Stamp`] first.
pub(crate) struct Column<T> {
    rows: Rows,
    /// One value per row (gone rows keep a stale value until compacted).
    data: Vec<T>,
    stamp: Stamped,
    ordered: OnceLock<Box<(Rows, Vec<T>)>>,
}

impl<T> Default for Column<T> {
    fn default() -> Self {
        Column {
            rows: Rows::from_sorted(Vec::new()),
            data: Vec::new(),
            stamp: Stamped::default(),
            ordered: OnceLock::new(),
        }
    }
}

impl<T: Component> Column<T> {
    fn canonical(&self) -> Option<&(Rows, Vec<T>)> {
        (!self.rows.sorted).then(|| {
            self.ordered
                .get_or_init(|| {
                    let mut order: Vec<_> = (0..self.data.len()).filter(|&row| !self.rows.is_gone(row)).collect();
                    order.sort_unstable_by_key(|&row| self.rows.ids[row]);
                    Box::new((
                        Rows::from_sorted(order.iter().map(|&row| self.rows.ids[row]).collect()),
                        order.iter().map(|&row| self.data[row]).collect(),
                    ))
                })
                .as_ref()
        })
    }

    pub(crate) fn rows(&self) -> &Rows {
        self.canonical().map_or(&self.rows, |c| &c.0)
    }
    pub(crate) fn data(&self) -> &[T] {
        self.canonical().map_or(&self.data, |c| &c.1)
    }
    pub(crate) fn physical(&self) -> (&Rows, &[T]) {
        (&self.rows, &self.data)
    }
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    #[inline]
    pub(crate) fn get(&self, id: EntityId) -> Option<&T> {
        self.rows.position(id).map(|row| &self.data[row])
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, id: EntityId) -> Option<&mut T> {
        let row = self.rows.position(id)?;
        self.stamp.changed();
        if !self.rows.sorted {
            self.ordered.take();
        }
        Some(&mut self.data[row])
    }

    #[inline(always)]
    pub(crate) fn insert(&mut self, id: EntityId, value: T) -> Option<T> {
        if self.rows.sorted && self.rows.ids.last().is_none_or(|last| *last < id) {
            self.stamp.changed();
            self.rows.push(id);
            self.data.push(value);
            return None;
        }
        self.insert_indexed(id, value)
    }

    // Keep index construction and replacement out of the ordered append's inlined body.
    #[inline(never)]
    fn insert_indexed(&mut self, id: EntityId, value: T) -> Option<T> {
        self.stamp.changed();
        if !self.rows.sorted {
            self.ordered.take();
        }
        if let Some(row) = self.rows.locate(id) {
            let previous = std::mem::replace(&mut self.data[row], value);
            if self.rows.is_gone(row) {
                self.rows.revive(row);
                None
            } else {
                Some(previous)
            }
        } else {
            self.rows.push(id);
            self.data.push(value);
            None
        }
    }

    #[inline(always)]
    pub(crate) fn remove(&mut self, id: EntityId) -> Option<T> {
        let &last = self.rows.ids.last()?;
        if id == last {
            // A previous pop may have exposed a tombstone; only live tails can pop again.
            if self.rows.is_gone(self.rows.ids.len() - 1) {
                return None;
            }
            self.stamp.changed();
            if !self.rows.sorted {
                self.ordered.take();
            }
            self.rows.pop();
            return self.data.pop();
        }
        if self.rows.sorted && (id < self.rows.ids[0] || id > last) {
            return None;
        }
        self.remove_indexed(id)
    }

    fn remove_indexed(&mut self, id: EntityId) -> Option<T> {
        let row = self.rows.position(id)?;
        self.stamp.changed();
        if !self.rows.sorted {
            self.ordered.take();
        }
        let value = self.data[row];
        if self.rows.kill(row) {
            self.compact();
        }
        Some(value)
    }

    pub(crate) fn compact(&mut self) {
        if !self.rows.sorted {
            self.ordered.take();
        }
        let data = &mut self.data;
        self.rows.compact(|from, to| data[to] = data[from]);
        data.truncate(self.rows.ids.len());
    }

    /// The rows and their values to write, and the stamp whoever writes one of them must say
    /// [`Stamped::changed`] of: for a visit that may turn out to write nothing.
    pub(crate) fn slices_unstamped(&mut self) -> (&Rows, &mut [T], &mut Stamped) {
        if !self.rows.sorted {
            // Adopt an existing ordered read view when available; otherwise create it once.
            self.canonical();
            let (rows, data) = *self.ordered.take().unwrap();
            self.rows = rows;
            self.data = data;
        } else {
            self.compact();
        }
        (&self.rows, &mut self.data, &mut self.stamp)
    }

    /// Have `id`'s value be what `change` makes of it; the column is only written (and stamped)
    /// if that is another value to the byte. Whether it was.
    #[inline]
    pub(crate) fn amend(&mut self, id: EntityId, change: impl FnOnce(&mut T)) -> bool {
        let Some(row) = self.rows.position(id) else { return false };
        let mut value = self.data[row];
        change(&mut value);
        if bytemuck::bytes_of(&value) == bytemuck::bytes_of(&self.data[row]) {
            return false;
        }
        self.stamp.changed();
        if !self.rows.sorted {
            self.ordered.take();
        }
        self.data[row] = value;
        true
    }
}

/// A column with its type erased, so a world can hold one of every schema component.
pub(crate) trait AnyColumn: Any + Send + Sync {
    /// A copy holding only the rows that are not gone.
    fn clone_box(&self) -> Box<dyn AnyColumn>;
    /// Make this column hold what `from` (a column of the same component, whose stamp is not
    /// this one's) does, as [`AnyColumn::clone_box`] would, in the storage already here: its
    /// stamp, and its rows with their layout and index (the values alone when the rows are
    /// already `from`'s: the same layout).
    fn copy_from(&mut self, from: &dyn AnyColumn);
    fn rows(&self) -> &Rows;
    /// The [`Stamp`] of what the column holds.
    fn stamp(&self) -> u64;
    /// That stamp with the digest kept of what the column holds.
    fn stamped(&self) -> &Stamped;
    fn remove_entity(&mut self, id: EntityId) -> bool;
    /// Remove the given IDs (ascending and unique).
    fn remove_entities(&mut self, ids: &[EntityId]);
    /// Make the rows of `ids` what `from` (a column of the same component) holds of them: its
    /// value, or no row where it has none. A row that is that already is not touched, nor is the
    /// stamp when none changes.
    fn adopt(&mut self, from: &dyn AnyColumn, ids: &[EntityId]);
    /// The values of every row (gone ones included) as raw bytes, in row order.
    fn bytes(&self) -> &[u8];
    /// Replace the contents from ids and raw bytes (sorted, as a snapshot holds them).
    fn load(&mut self, ids: &[u8], bytes: &[u8]);
    /// Make the column hold `ids` and `bytes` (sorted, as a snapshot holds them), changing only
    /// what differs: nothing at all (the stamp stays) when it holds them already, only the
    /// values when its rows are the same ids. Exactly what [`AnyColumn::load`] leaves.
    fn update(&mut self, ids: &[u8], bytes: &[u8]);
    fn get_json(&self, id: EntityId) -> Option<serde_json::Value>;
    fn set_json(&mut self, id: EntityId, value: serde_json::Value) -> Result<(), String>;
    /// Append the values of every row that is not gone, as a JSON array of `[id, value]` pairs.
    fn write_json(&self, out: &mut Vec<u8>);
    /// Replace the contents with `values`, a JSON array of `[id, value]` pairs of exactly this
    /// component, ids strictly increasing and every one in `alive`. On `Err` the column is
    /// unchanged (and the caller reads the values another way).
    fn read_json(&mut self, values: &str, alive: &Entities) -> Result<(), String>;
}

impl<T: Component> AnyColumn for Column<T> {
    fn clone_box(&self) -> Box<dyn AnyColumn> {
        let rows = self.rows();
        let data = self.data();
        if !rows.dirty() {
            return Box::new(Column {
                rows: Rows::from_sorted(rows.ids.clone()),
                data: data.to_vec(),
                stamp: self.stamp.clone(),
                ordered: OnceLock::new(),
            });
        }
        let alive: Vec<_> = (0..data.len()).filter(|&row| !rows.is_gone(row)).collect();
        Box::new(Column {
            rows: Rows::from_sorted(alive.iter().map(|&row| rows.ids[row]).collect()),
            data: alive.iter().map(|&row| data[row]).collect(),
            stamp: self.stamp.clone(),
            ordered: OnceLock::new(),
        })
    }

    fn copy_from(&mut self, from: &dyn AnyColumn) {
        let from: &dyn Any = from;
        let from = from.downcast_ref::<Column<T>>().expect("a column of the same component");
        let (rows, data) = (from.rows(), from.data());
        self.ordered.take();
        if rows.dirty() {
            // Rows removed and not compacted yet: copied without them, as `clone_box` does.
            let mut ids = std::mem::take(&mut self.rows.ids);
            ids.clear();
            self.data.clear();
            for (row, (&id, &value)) in rows.ids.iter().zip(data).enumerate() {
                if !rows.is_gone(row) {
                    ids.push(id);
                    self.data.push(value);
                }
            }
            self.rows = Rows::from_sorted(ids);
        } else {
            if self.rows.layout() != rows.layout() {
                self.rows.clone_from(rows);
            }
            self.data.clear();
            self.data.extend_from_slice(data);
        }
        self.stamp = from.stamp.clone();
    }

    fn rows(&self) -> &Rows {
        Column::rows(self)
    }

    fn stamp(&self) -> u64 {
        self.stamp.get()
    }

    fn stamped(&self) -> &Stamped {
        &self.stamp
    }

    fn remove_entity(&mut self, id: EntityId) -> bool {
        self.remove(id).is_some()
    }

    fn remove_entities(&mut self, ids: &[EntityId]) {
        let Some(&last) = self.rows.ids.last() else { return };
        let Some(&first) = ids.first() else { return };
        if self.rows.sorted && (last < first || self.rows.ids[0] > ids[ids.len() - 1]) {
            return;
        }
        // Prefer point lookups to scanning more than four rows per ID. Unordered columns
        // already have an index and cannot be merged.
        if !self.rows.sorted || self.rows.ids.len() > ids.len().saturating_mul(4) {
            for &id in ids {
                self.remove(id);
            }
            return;
        }
        let before = self.rows.dead;
        let compact = self.rows.kill_sorted(ids);
        if self.rows.dead != before && !crate::fault!("kernel.batch_remove_keeps_stamp") {
            self.stamp.changed();
            if compact {
                self.compact();
            }
        }
    }

    fn adopt(&mut self, from: &dyn AnyColumn, ids: &[EntityId]) {
        let from: &dyn Any = from;
        let from = from.downcast_ref::<Column<T>>().expect("a column of the same component");
        for &id in ids {
            match (from.get(id), self.get(id)) {
                (Some(value), Some(mine)) if bytemuck::bytes_of(value) == bytemuck::bytes_of(mine) => {}
                (Some(&value), _) => {
                    self.insert(id, value);
                }
                (None, Some(_)) => {
                    self.remove(id);
                }
                (None, None) => {}
            }
        }
    }

    fn bytes(&self) -> &[u8] {
        bytemuck::cast_slice(self.data())
    }

    fn load(&mut self, ids: &[u8], bytes: &[u8]) {
        self.stamp.changed();
        self.ordered.take();
        // The snapshot reader validated every column before committing any changes. Reuse
        // capacities, and read unaligned data without assuming alignment of network buffers.
        let mut sorted = std::mem::take(&mut self.rows.ids);
        sorted.clear();
        sorted.extend(ids.as_chunks::<8>().0.iter().map(|id| EntityId(u64::from_le_bytes(*id))));
        self.rows = Rows::from_sorted(sorted);
        self.data.clear();
        if size_of::<T>() == 0 {
            self.data.resize(self.rows.ids.len(), T::zeroed());
        } else {
            self.data.extend(bytes.chunks_exact(size_of::<T>()).map(bytemuck::pod_read_unaligned::<T>));
        }
    }

    fn update(&mut self, ids: &[u8], bytes: &[u8]) {
        if !self.rows.sorted || self.rows.dirty() || bytemuck::cast_slice::<EntityId, u8>(&self.rows.ids) != ids {
            self.load(ids, bytes);
        } else if AnyColumn::bytes(self) != bytes {
            self.stamp.changed();
            self.ordered.take();
            if size_of::<T>() != 0 {
                for (value, raw) in self.data.iter_mut().zip(bytes.chunks_exact(size_of::<T>())) {
                    *value = bytemuck::pod_read_unaligned(raw);
                }
            }
        }
    }

    fn get_json(&self, id: EntityId) -> Option<serde_json::Value> {
        self.get(id).and_then(|v| serde_json::to_value(v).ok())
    }

    fn set_json(&mut self, id: EntityId, value: serde_json::Value) -> Result<(), String> {
        let value: T = serde_json::from_value(value).map_err(|e| format!("{}: {e}", T::NAME))?;
        self.insert(id, value);
        Ok(())
    }

    fn write_json(&self, out: &mut Vec<u8>) {
        struct Pairs<'a, T>(&'a Column<T>);
        impl<T: Component> serde::Serialize for Pairs<'_, T> {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                use serde::ser::SerializeSeq;
                let column = self.0;
                let rows = column.rows();
                let data = column.data();
                let mut seq = s.serialize_seq(Some(rows.len()))?;
                for (row, id) in rows.ids.iter().enumerate() {
                    if !rows.is_gone(row) {
                        seq.serialize_element(&(id.0, &data[row]))?;
                    }
                }
                seq.end()
            }
        }
        serde_json::to_writer(out, &Pairs(self)).expect("component values serialise");
    }

    fn read_json(&mut self, values: &str, alive: &Entities) -> Result<(), String> {
        let pairs: Vec<(u64, T)> = serde_json::from_str(values).map_err(|e| format!("{}: {e}", T::NAME))?;
        if !pairs.is_sorted_by(|a, b| a.0 < b.0) || pairs.iter().any(|(id, _)| !alive.contains(EntityId(*id))) {
            return Err(format!("{}: values out of order or of entities not alive", T::NAME));
        }
        let (ids, data): (Vec<EntityId>, Vec<T>) = pairs.into_iter().map(|(id, v)| (EntityId(id), v)).unzip();
        self.stamp.changed();
        self.ordered.take();
        self.rows = Rows::from_sorted(ids);
        self.data = data;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_digest_is_kept_exactly_as_long_as_its_stamp() {
        let wide = |low: u64| (0xfeed_u128 << 64) | low as u128;
        let mut taken = 0;
        let mut stamped = Stamped::default();
        assert_eq!(stamped.digest(|| {
            taken += 1;
            wide(1)
        }), wide(1));
        assert_eq!(stamped.digest(|| unreachable!("kept")), wide(1));
        // A copy holds the same contents: the same stamp, and the digest with it.
        let copy = stamped.clone();
        assert_eq!(copy.get(), stamped.get());
        assert_eq!(copy.digest(|| unreachable!("copied")), wide(1));
        // A change leaves the kept digest behind, on the changed side alone.
        stamped.changed();
        assert_eq!(stamped.digest(|| {
            taken += 1;
            wide(2)
        }), wide(2));
        assert_eq!(copy.digest(|| unreachable!("still its own")), wide(1));
        assert_ne!(copy.get(), stamped.get());
        // Changed and copied before anything asked: the copy has the new stamp and no digest.
        stamped.changed();
        let fresh = stamped.clone();
        assert_eq!(fresh.get(), stamped.get());
        assert_eq!(fresh.digest(|| {
            taken += 1;
            wide(3)
        }), wide(3));
        assert_eq!(stamped.digest(|| {
            taken += 1;
            wide(3)
        }), wide(3), "each takes its own: a digest is of contents, and theirs are equal");
        assert_eq!(taken, 4);
    }
}
