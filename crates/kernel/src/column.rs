use std::any::Any;
use std::ops::Range;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::component::Component;
use crate::id::EntityId;
use crate::ranks::{Ranks, Word, count, rows_marked};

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

/// Which entities a column holds, row by row.
///
/// Rows are appended and marked gone in place, and put in order (by id, nothing gone) by [`Rows::settle`]: when someone
/// is about to write them all, and at the end of every step. In between, rows appended out of order lie behind those in
/// order, so what a step attaches to a few entities costs those few, not the column.
///
/// Rows are identified by their `layout`, a [`Stamp`] of the ids, the rows gone and their order (so of everything else
/// here, which follows from them): every change to them replaces it, a copy keeps it. Equal layouts are the same rows,
/// wherever they are read: what a cached plan of rows (`crate::query::JoinCache`) is checked by.
#[derive(Default)]
pub(crate) struct Rows {
    pub(crate) ids: Vec<EntityId>,
    /// One bit per row: removed, not yet dropped. Empty when nothing is gone.
    gone: Vec<u64>,
    /// How many rows are gone.
    dead: usize,
    /// How many rows, from the first on, are in id order: the rest are late.
    ordered: usize,
    /// Where the rows in order are, those gone too.
    ranks: Ranks,
    /// Where the late rows are, once they are more than [`SCANNED`]: a row's number and one more, at the first place
    /// free from the hash of its id on (0: free).
    late: Vec<u32>,
    layout: Stamp,
}

/// As many late rows as are found by looking at each.
const SCANNED: usize = 8;

impl Clone for Rows {
    fn clone(&self) -> Self {
        let mut rows = Rows::default();
        rows.clone_from(self);
        rows
    }

    /// The same rows, with `source`'s layout, copied into the storage already here.
    fn clone_from(&mut self, source: &Self) {
        self.ids.clone_from(&source.ids);
        self.gone.clone_from(&source.gone);
        self.dead = source.dead;
        self.ordered = source.ordered;
        self.ranks.copy_from(&source.ranks);
        self.late.clone_from(&source.late);
        self.layout = source.layout.clone();
    }
}

impl Rows {
    pub(crate) fn from_sorted(ids: Vec<EntityId>) -> Rows {
        let mut rows = Rows { ids, ..Default::default() };
        rows.ordered = rows.ids.len();
        rows.ranks.rank(&rows.ids);
        rows
    }

    /// Hold `ids` (ascending, each once) instead, in the storage already here.
    fn reset(&mut self, ids: impl Iterator<Item = EntityId>) {
        self.layout.changed();
        self.ids.clear();
        self.ids.extend(ids);
        self.gone.clear();
        self.dead = 0;
        self.ordered = self.ids.len();
        self.ranks.rank(&self.ids);
        self.late.clear();
    }

    /// Rows that are not gone.
    pub(crate) fn len(&self) -> usize {
        self.ids.len() - self.dead
    }

    /// Whether any row is gone (so whole-slice fast paths do not apply).
    pub(crate) fn dirty(&self) -> bool {
        self.dead > 0
    }

    #[inline(always)]
    pub(crate) fn is_gone(&self, row: usize) -> bool {
        self.dead > 0 && self.gone.get(row / 64).is_some_and(|w| w & (1 << (row % 64)) != 0)
    }

    /// Whether the rows are in id order, those gone among them.
    #[inline(always)]
    pub(crate) fn sorted(&self) -> bool {
        self.ordered == self.ids.len()
    }

    pub(crate) fn layout(&self) -> u64 {
        self.layout.get()
    }

    /// Where the rows in order are.
    pub(crate) fn ranks(&self) -> &Ranks {
        &self.ranks
    }

    /// Where `id` is stored, gone or not.
    #[inline(always)]
    pub(crate) fn locate(&self, id: EntityId) -> Option<usize> {
        match self.ranks.row(id) {
            None if !self.sorted() => self.locate_late(id),
            row => row,
        }
    }

    #[inline(never)]
    fn locate_late(&self, id: EntityId) -> Option<usize> {
        if self.late.is_empty() {
            return self.ids[self.ordered..].iter().position(|&held| held == id).map(|at| self.ordered + at);
        }
        self.places(id).map(|at| self.late[at]).take_while(|&held| held != 0).map(|held| held as usize - 1).find(|&row| self.ids[row] == id)
    }

    /// The places of `late` a row of `id` may be at, one after another.
    fn places(&self, id: EntityId) -> impl Iterator<Item = usize> + use<> {
        // Fibonacci hashing (Knuth, TAOCP 6.4): ids one after another land far apart.
        let n = self.late.len();
        let first = (id.0.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - n.trailing_zeros())) as usize;
        (0..n).map(move |step| (first + step) & (n - 1))
    }

    /// The row of `id` if it is there and not gone.
    #[inline(always)]
    pub(crate) fn position(&self, id: EntityId) -> Option<usize> {
        self.locate(id).filter(|&row| !self.is_gone(row))
    }

    /// Mark `row` gone. Returns true when so many are that they are worth dropping.
    fn kill(&mut self, row: usize) -> bool {
        self.layout.changed();
        if self.gone.is_empty() {
            self.gone.resize(self.ids.len().div_ceil(64), 0);
        }
        self.gone[row / 64] |= 1 << (row % 64);
        self.dead += 1;
        self.dead * 2 > self.ids.len()
    }

    fn revive(&mut self, row: usize) {
        self.layout.changed();
        self.gone[row / 64] &= !(1 << (row % 64));
        self.dead -= 1;
        if self.dead == 0 {
            self.gone.clear();
        }
    }

    /// Append a row: a late one if `id` is not after the last or one before it was late.
    #[inline]
    fn push(&mut self, id: EntityId) {
        self.layout.changed();
        let row = self.ids.len();
        let in_order = self.sorted() && self.ids.last().is_none_or(|last| *last < id);
        self.ids.push(id);
        if in_order {
            self.ordered += 1;
            self.ranks.push(id, row);
        } else {
            self.place_late(row);
        }
        if self.dead > 0 && self.gone.len() * 64 <= row {
            self.gone.push(0);
        }
    }

    /// Have the last row, a late one, be found.
    fn place_late(&mut self, row: usize) {
        let late = self.ids.len() - self.ordered;
        if late <= SCANNED {
            return;
        }
        let mut from = row;
        if late * 2 > self.late.len() {
            self.late.clear();
            self.late.resize((late * 4).next_power_of_two(), 0);
            from = self.ordered;
        }
        for row in from..self.ids.len() {
            let at = self.places(self.ids[row]).find(|&at| self.late[at] == 0).expect("a place is free");
            self.late[at] = u32::try_from(row + 1).expect("component row fits u32");
        }
    }

    /// Insert `id`, which is not there, where it belongs.
    fn insert(&mut self, id: EntityId) {
        self.settle(&mut vec![(); self.ids.len()]);
        self.layout.changed();
        self.ids.insert(self.ranks.before(id), id);
        self.ordered += 1;
        if !self.ranks.adopt(&[id]) {
            self.ranks.rank(&self.ids);
        }
    }

    /// Remove the last row, which is in order and not gone.
    #[inline]
    fn pop(&mut self) {
        self.layout.changed();
        if let Some(id) = self.ids.pop() {
            self.ordered -= 1;
            self.ranks.pop(id);
        }
        if self.dead > 0 {
            self.gone.truncate(self.ids.len().div_ceil(64));
        }
    }

    /// Put the rows in id order and drop those gone, and their values in `data` with them.
    fn settle<T: Copy>(&mut self, data: &mut Vec<T>) {
        if self.dead == 0 && self.sorted() {
            return;
        }
        self.layout.changed();
        if self.dead > 0 {
            let left = self.ordered - rows_marked(&self.gone).take_while(|&row| row < self.ordered).count();
            let good = self.ranks.drop_gone(&self.ids, &self.gone, left);
            close_up(&mut self.ids, &self.gone);
            close_up(data, &self.gone);
            self.gone.clear();
            self.dead = 0;
            self.ordered = left;
            if !good {
                self.ranks.rank(&self.ids[..left]);
            }
        }
        if !self.sorted() {
            let first = self.ordered;
            let order = order_of(&self.ids[first..]);
            let late: Vec<EntityId> = order.iter().map(|&at| self.ids[first + at as usize]).collect();
            let before: Vec<usize> = late.iter().map(|&id| self.ranks.before(id)).collect();
            lay_in(&mut self.ids, first, &order, &before);
            lay_in(data, first, &order, &before);
            self.ordered = self.ids.len();
            if !self.ranks.adopt(&late) {
                self.ranks.rank(&self.ids);
            }
        }
        self.late.clear();
    }

    /// Ids of the rows that are not gone, in order.
    pub(crate) fn alive(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.ids.iter().enumerate().filter(|&(row, _)| !self.is_gone(row)).map(|(_, &id)| id)
    }
}

/// Move the values of rows not `gone` (a bit each) over those that are: all between two gone at once.
fn close_up<T: Copy>(data: &mut Vec<T>, gone: &[u64]) {
    let (mut to, mut from) = (0, 0);
    for row in rows_marked(gone) {
        move_rows(data, from..row, to);
        to += row - from;
        from = row + 1;
    }
    let rest = data.len() - from;
    move_rows(data, from..from + rest, to);
    data.truncate(to + rest);
}

/// Put the values from row `first` on among those before it, in the `order` given: the `k`th after `before[k]` of
/// them. From the last on, so that all those between two move up at once.
fn lay_in<T: Copy>(data: &mut [T], first: usize, order: &[u32], before: &[usize]) {
    let late: Vec<T> = order.iter().map(|&at| data[first + at as usize]).collect();
    let mut end = first;
    for (k, (&row, &value)) in before.iter().zip(&late).enumerate().rev() {
        move_rows(data, row..end, row + k + 1);
        data[row + k] = value;
        end = row;
    }
}

/// Move the values of `rows` to row `to` on. A few are moved one by one, which costs less than the call that moves many.
#[inline(always)]
fn move_rows<T: Copy>(data: &mut [T], rows: Range<usize>, to: usize) {
    if rows.start == to {
        return;
    }
    if rows.len() > 8 {
        data.copy_within(rows, to);
    } else if to < rows.start {
        for at in 0..rows.len() {
            data[to + at] = data[rows.start + at];
        }
    } else {
        for at in (0..rows.len()).rev() {
            data[to + at] = data[rows.start + at];
        }
    }
}

/// The places of `ids` (each there once) in id order. Ids near each other are counted into place: with a bit set for
/// each, an id's place is how many bits are before its own.
fn order_of(ids: &[EntityId]) -> Vec<u32> {
    let n = u32::try_from(ids.len()).expect("component row fits u32");
    let mut order: Vec<u32> = (0..n).collect();
    let (first, last) = ids.iter().fold((u64::MAX, 0), |(lo, hi), id| (lo.min(id.0 / 64), hi.max(id.0 / 64)));
    if ids.len() < 32 || last - first > 2 * ids.len() as u64 {
        order.sort_unstable_by_key(|&at| ids[at as usize]);
        return order;
    }
    let mut words = vec![Word { held: 0, before: 0 }; (last - first) as usize + 1];
    for id in ids {
        words[(id.0 / 64 - first) as usize].held |= 1 << (id.0 % 64);
    }
    count(&mut words);
    for (at, id) in (0..n).zip(ids) {
        order[words[(id.0 / 64 - first) as usize].row(1 << (id.0 % 64))] = at;
    }
    order
}

/// The world's live entities: [`Rows`] without a payload, always in order, and the [`Stamp`] of the list (with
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

    #[inline]
    pub(crate) fn contains(&self, id: EntityId) -> bool {
        self.rows.position(id).is_some()
    }

    /// Add a new id, larger than any before it in this partition (or anywhere, when restoring).
    pub(crate) fn add(&mut self, id: EntityId) {
        self.stamp.changed();
        if self.rows.ids.last().is_none_or(|last| *last < id) {
            self.rows.push(id);
            return;
        }
        match self.rows.locate(id) {
            Some(row) if self.rows.is_gone(row) => self.rows.revive(row),
            Some(_) => unreachable!("entity ids are never reused"),
            None => self.rows.insert(id),
        }
    }

    /// Remove `id`; false if it was not alive.
    pub(crate) fn remove(&mut self, id: EntityId) -> bool {
        let Some(row) = self.rows.position(id) else { return false };
        self.stamp.changed();
        if row + 1 == self.rows.ids.len() {
            self.rows.pop();
        } else if self.rows.kill(row) {
            self.settle();
        }
        true
    }

    /// Drop the rows of ids removed: the list is the same.
    pub(crate) fn settle(&mut self) {
        self.rows.settle(&mut vec![(); self.rows.ids.len()]);
    }

    /// Replace the list with `ids` (sorted, unique), reusing its storage.
    pub(crate) fn load(&mut self, ids: impl Iterator<Item = EntityId>) {
        self.stamp.changed();
        self.rows.reset(ids);
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.rows.alive()
    }

    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }
}

/// Storage for one component type. Entities are looked up in the rows as they lie; iteration and encoding read them in
/// id order, which they are in but for what the running step attached out of order: whoever reads them all then has an
/// ordered copy made ([`Column::canonical`]), kept until the column changes.
///
/// Rows and values are private to this module so that every change goes through a method here,
/// and each of those that can change what is stored clears the column's [`Stamp`] first.
pub(crate) struct Column<T> {
    rows: Rows,
    /// One value per row (gone rows keep a stale value until dropped).
    data: Vec<T>,
    stamp: Stamped,
    copy: OnceLock<Box<(Rows, Vec<T>)>>,
}

impl<T> Default for Column<T> {
    fn default() -> Self {
        Column { rows: Rows::default(), data: Vec::new(), stamp: Stamped::default(), copy: OnceLock::new() }
    }
}

impl<T: Component> Column<T> {
    fn canonical(&self) -> Option<&(Rows, Vec<T>)> {
        (!self.rows.sorted()).then(|| {
            &**self.copy.get_or_init(|| {
                let (mut rows, mut data) = (self.rows.clone(), self.data.clone());
                rows.settle(&mut data);
                Box::new((rows, data))
            })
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

    /// What is stored is about to change.
    #[inline(always)]
    fn change(&mut self) {
        self.stamp.changed();
        if !self.rows.sorted() {
            self.copy.take();
        }
    }

    #[inline]
    pub(crate) fn get(&self, id: EntityId) -> Option<&T> {
        self.rows.position(id).map(|row| &self.data[row])
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, id: EntityId) -> Option<&mut T> {
        let row = self.rows.position(id)?;
        self.change();
        Some(&mut self.data[row])
    }

    #[inline(always)]
    pub(crate) fn insert(&mut self, id: EntityId, value: T) -> Option<T> {
        if self.rows.sorted() && self.rows.ids.last().is_none_or(|last| *last < id) {
            self.stamp.changed();
            self.rows.push(id);
            self.data.push(value);
            return None;
        }
        self.insert_late(id, value)
    }

    // Keep replacement and rows out of order out of the ordered append's inlined body.
    #[inline(never)]
    fn insert_late(&mut self, id: EntityId, value: T) -> Option<T> {
        self.change();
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
        let row = self.rows.position(id)?;
        Some(self.remove_row(row))
    }

    /// Remove `row`, which is not gone.
    #[inline(never)]
    fn remove_row(&mut self, row: usize) -> T {
        self.change();
        let value = self.data[row];
        if row + 1 == self.rows.ids.len() && self.rows.sorted() {
            self.rows.pop();
            self.data.pop();
        } else if self.rows.kill(row) {
            self.settle();
        }
        value
    }

    /// Put the rows in id order and drop those gone, so that whole slices can be read and written. The contents are
    /// the same, and so is the stamp.
    pub(crate) fn settle(&mut self) {
        if !self.rows.sorted() {
            self.copy.take();
        }
        self.rows.settle(&mut self.data);
    }

    /// The rows and their values to write, and the stamp whoever writes one of them must say
    /// [`Stamped::changed`] of: for a visit that may turn out to write nothing.
    pub(crate) fn slices_unstamped(&mut self) -> (&Rows, &mut [T], &mut Stamped) {
        self.settle();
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
        self.change();
        self.data[row] = value;
        true
    }
}

/// A column with its type erased, so a world can hold one of every schema component.
pub(crate) trait AnyColumn: Any + Send + Sync {
    /// A copy, in order and holding only the rows that are not gone.
    fn clone_box(&self) -> Box<dyn AnyColumn>;
    /// Make this column hold what `from` (a column of the same component, whose stamp is not
    /// this one's) does, as [`AnyColumn::clone_box`] would, in the storage already here: its
    /// stamp, and its rows with their layout (the values alone when the rows are already
    /// `from`'s: the same layout).
    fn copy_from(&mut self, from: &dyn AnyColumn);
    fn rows(&self) -> &Rows;
    /// The [`Stamp`] of what the column holds.
    fn stamp(&self) -> u64;
    /// That stamp with the digest kept of what the column holds.
    fn stamped(&self) -> &Stamped;
    /// [`Column::settle`].
    fn settle(&mut self);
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
        let mut copy =
            Column { rows: self.rows().clone(), data: self.data().to_vec(), stamp: self.stamp.clone(), copy: OnceLock::new() };
        copy.settle();
        Box::new(copy)
    }

    fn copy_from(&mut self, from: &dyn AnyColumn) {
        let from: &dyn Any = from;
        let from = from.downcast_ref::<Column<T>>().expect("a column of the same component");
        let (rows, data) = (from.rows(), from.data());
        self.copy.take();
        if self.rows.layout() != rows.layout() {
            self.rows.clone_from(rows);
        }
        self.data.clear();
        self.data.extend_from_slice(data);
        self.rows.settle(&mut self.data);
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

    fn settle(&mut self) {
        Column::settle(self);
    }

    fn remove_entity(&mut self, id: EntityId) -> bool {
        self.remove(id).is_some()
    }

    fn remove_entities(&mut self, ids: &[EntityId]) {
        let before = self.rows.len();
        let mut settle = false;
        for &id in ids {
            if let Some(row) = self.rows.position(id) {
                settle = self.rows.kill(row);
            }
        }
        if self.rows.len() != before && !crate::fault!("kernel.batch_remove_keeps_stamp") {
            self.change();
            if settle {
                self.settle();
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
        self.change();
        // The snapshot reader validated every column before committing any changes. Reuse
        // capacities, and read unaligned data without assuming alignment of network buffers.
        self.rows.reset(ids.as_chunks::<8>().0.iter().map(|id| EntityId(u64::from_le_bytes(*id))));
        self.data.clear();
        if size_of::<T>() == 0 {
            self.data.resize(self.rows.ids.len(), T::zeroed());
        } else {
            self.data.extend(bytes.chunks_exact(size_of::<T>()).map(bytemuck::pod_read_unaligned::<T>));
        }
    }

    fn update(&mut self, ids: &[u8], bytes: &[u8]) {
        if !self.rows.sorted() || self.rows.dirty() || bytemuck::cast_slice::<EntityId, u8>(&self.rows.ids) != ids {
            self.load(ids, bytes);
        } else if AnyColumn::bytes(self) != bytes {
            self.stamp.changed();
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
        self.change();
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
