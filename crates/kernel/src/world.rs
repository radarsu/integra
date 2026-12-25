use std::any::Any;
use std::iter::{Copied, Zip};
use std::slice;
use std::sync::Arc;

use crate::column::{AnyColumn, Column, Entities, Rows};
use crate::component::{Component, Schema};
use crate::derived::Derived;
use crate::id::EntityId;
use crate::query::{JoinCache, Matches, fold_run};
use crate::random::Random;
use crate::ranks::Word;
use crate::signal::{Signal, Signals};

/// All the state of one simulation: entities and their components.
///
/// A `World` is deliberately dumb storage: it has no clock, runs no code on its own and holds
/// nothing a snapshot would miss. [`Schedule`](crate::Schedule) advances it; everything else
/// (servers, replays, agent tools) reads it, snapshots it or forks it.
pub struct World {
    pub(crate) schema: Arc<Schema>,
    pub(crate) partition: u16,
    pub(crate) tick: u64,
    pub(crate) next_sequence: u64,
    /// Live entities, sorted. Always contains [`EntityId::WORLD`].
    pub(crate) entities: Entities,
    /// One column per schema component, in schema order.
    pub(crate) columns: Vec<Box<dyn AnyColumn>>,
    /// What the last tick emitted ([`crate::signal`]): not state, in no snapshot or hash.
    pub(crate) signals: Signals,
    joins: JoinCache,
    /// What was worked out from this world and is kept with it ([`crate::derived`]): not state, in
    /// no snapshot or hash, and none of it in a clone.
    pub(crate) derived: Derived,
    /// Where the rules' notes go, if a driver hears them ([`crate::notes`]): no state, and none in a clone.
    pub(crate) notes: Option<crate::notes::Notes>,
}

impl Clone for World {
    fn clone(&self) -> Self {
        World {
            schema: self.schema.clone(),
            partition: self.partition,
            tick: self.tick,
            next_sequence: self.next_sequence,
            entities: self.entities.clone(),
            columns: self.columns.iter().map(|c| c.clone_box()).collect(),
            signals: self.signals.clone(),
            joins: JoinCache::default(),
            derived: Derived::default(),
            notes: None,
        }
    }

    /// Make this world a copy of `source`, the same as [`World::clone`] makes, in the storage
    /// this one holds: costs what differs between them, not what there is. A column (or the list
    /// of entities) whose [stamp](World::column_stamp) is `source`'s holds what it does already
    /// and is not touched; the others are copied, with `source`'s stamps, and their rows with
    /// their layout, so a join cached over rows that are the same in both stays good. What this
    /// world holds of what was worked out from it ([`World::derived`]) stays its own. For a world
    /// brought back to another again and again: a client's prediction rebuilt from the confirmed
    /// world, a timeline's spare storage filled with a state.
    fn clone_from(&mut self, source: &Self) {
        if self.schema.fingerprint() != source.schema.fingerprint() || self.columns.len() != source.columns.len() {
            *self = source.clone();
            return;
        }
        self.schema.clone_from(&source.schema);
        self.partition = source.partition;
        self.tick = source.tick.max(self.tick * u64::from(crate::fault!("kernel.clone_from_keeps_later_tick")));
        self.next_sequence = source.next_sequence;
        self.entities.clone_from(&source.entities);
        for (column, from) in self.columns.iter_mut().zip(&source.columns) {
            if column.stamp() != from.stamp() {
                column.copy_from(&**from);
            }
        }
        self.signals.clone_from(&source.signals);
    }
}

impl World {
    /// An empty world at tick 0: just the world entity, with a zero-seeded [`Random`] resource.
    pub fn new(schema: Arc<Schema>) -> World {
        let columns = schema.components().iter().map(|c| (c.new_column)()).collect();
        let mut world = World {
            schema,
            partition: 0,
            tick: 0,
            next_sequence: 1,
            entities: Entities::from_sorted(vec![EntityId::WORLD]),
            columns,
            signals: Signals::new(0),
            joins: JoinCache::default(),
            derived: Derived::default(),
            notes: None,
        };
        world.insert_resource(Random::seeded(0));
        world
    }

    pub fn schema(&self) -> &Arc<Schema> {
        &self.schema
    }

    /// The tick the next [`TickInput`](crate::TickInput) must be for.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// Live entities in id order, starting with [`EntityId::WORLD`].
    pub fn entities(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.entities.iter()
    }

    /// How many entities are alive, [`EntityId::WORLD`] included.
    pub fn entity_count(&self) -> usize {
        self.entities.len()
    }

    pub fn contains(&self, id: EntityId) -> bool {
        self.entities.contains(id)
    }

    // ---- entities -------------------------------------------------------------------------

    pub fn spawn(&mut self) -> EntityId {
        let id = EntityId::new(self.partition, self.next_sequence);
        self.next_sequence += 1;
        self.entities.add(id);
        id
    }

    /// Remove an entity and all its components. Returns false if it was not alive.
    pub fn despawn(&mut self, id: EntityId) -> bool {
        assert_ne!(id, EntityId::WORLD, "the world entity cannot be despawned");
        if !self.entities.remove(id) {
            return false;
        }
        for column in &mut self.columns {
            column.remove_entity(id);
        }
        true
    }

    /// Remove a batch of entities and their components. Returns the number that were alive.
    /// IDs can repeat and arrive in any order. As with [`World::despawn`], the world itself
    /// cannot be removed.
    pub fn despawn_many(&mut self, ids: &[EntityId]) -> usize {
        match ids {
            [] => return 0,
            [id] => return usize::from(self.despawn(*id)),
            _ => {}
        }
        assert!(!ids.contains(&EntityId::WORLD), "the world entity cannot be despawned");
        // Removing from the live list also weeds out duplicates and stale IDs. Visit each
        // column just once, with the same sorted list for its range and intersection tests.
        let mut removed: Vec<_> = ids.iter().copied().filter(|&id| self.entities.remove(id)).collect();
        if !removed.is_empty() {
            removed.sort_unstable();
            for column in &mut self.columns {
                column.remove_entities(&removed);
            }
        }
        removed.len()
    }

    /// Put every column's rows in order, with none kept for what was removed, so that whoever reads the world next
    /// reads whole slices. What the world holds is the same. Every step ends with it.
    pub(crate) fn settle(&mut self) {
        self.entities.settle();
        for column in &mut self.columns {
            column.settle();
        }
    }

    // ---- components -----------------------------------------------------------------------

    /// Attach (or replace) a component. Panics if the entity is not alive or the component is not
    /// in the schema: both are programming errors, not runtime conditions.
    pub fn insert<T: Component>(&mut self, id: EntityId, value: T) -> Option<T> {
        assert!(self.contains(id), "insert `{}` on entity {id}, which is not alive", T::NAME);
        self.column_mut::<T>().insert(id, value)
    }

    pub fn remove<T: Component>(&mut self, id: EntityId) -> Option<T> {
        self.column_mut::<T>().remove(id)
    }

    #[inline]
    pub fn get<T: Component>(&self, id: EntityId) -> Option<&T> {
        self.column::<T>().get(id)
    }

    #[inline]
    pub fn get_mut<T: Component>(&mut self, id: EntityId) -> Option<&mut T> {
        self.column_mut::<T>().get_mut(id)
    }

    /// Have `id`'s `T` be what `change` makes of it, if it has one. Unlike [`World::get_mut`],
    /// the column only counts as changed (its stamp, so the world's hash work and whatever is
    /// derived from the column) when `change` left another value, to the byte. Whether it did.
    ///
    /// For a rule that settles a value every tick and mostly settles it where it was.
    #[inline]
    pub fn amend<T: Component>(&mut self, id: EntityId, change: impl FnOnce(&mut T)) -> bool {
        self.column_mut::<T>().amend(id, change)
    }

    /// Have `id`'s `T` be `value`: [`World::insert`] where it has none or another (to the byte),
    /// nothing where it has that one already. Whether the world was written.
    pub fn put<T: Component>(&mut self, id: EntityId, value: T) -> bool {
        if self.get::<T>(id).is_some_and(|held| bytemuck::bytes_of(held) == bytemuck::bytes_of(&value)) {
            return false;
        }
        self.insert(id, value);
        true
    }

    pub fn has<T: Component>(&self, id: EntityId) -> bool {
        self.get::<T>(id).is_some()
    }

    /// Every `T` in the world, looked up by entity id: [`World::get`] with the component's
    /// column found once instead of on every call. For a system that looks up many entities'
    /// `T` (targets, owners, parents).
    pub fn lookup<T: Component>(&self) -> Lookup<'_, T> {
        let column = self.column::<T>();
        let (rows, data) = column.physical();
        // A column holding every id from its first to its last, nothing removed, finds a row by
        // subtracting.
        let gapless = rows.sorted()
            && !rows.dirty()
            && rows.ids.last().zip(rows.ids.first()).is_some_and(|(l, f)| l.0 - f.0 == (rows.ids.len() - 1) as u64);
        let (words, base) = rows.ranks().near();
        Lookup {
            rows,
            data,
            words,
            base,
            whole: rows.sorted() && !rows.dirty(),
            first: if gapless { rows.ids.first().map(|f| f.0) } else { None },
        }
    }

    // ---- signals: what a tick emits, never state (`crate::signal`) ---------------------------

    /// Emit `signal` in this tick: for whoever shows it, never for a rule to read. Panics if its
    /// kind is not in the schema.
    pub fn emit<T: Signal>(&mut self, signal: T) {
        let kind = self.schema.signal_index::<T>() as u16;
        self.signals.push(kind, signal.parties(), bytemuck::bytes_of(&signal));
    }

    /// Emit a signal of schema kind `kind` about `parties`, already as bytes (`crate::edge`).
    pub(crate) fn push_signal(&mut self, kind: u16, parties: [EntityId; 2], bytes: &[u8]) {
        self.signals.push(kind, parties, bytes);
    }

    /// The signals of kind `T` the last tick emitted (the one stepping now, during a step), in
    /// the order emitted.
    pub fn emitted<T: Signal>(&self) -> impl Iterator<Item = T> + '_ {
        self.signals.of::<T>(&self.schema)
    }

    /// Change, in place, the signals of kind `T` this tick emitted so far (one blow that knocked
    /// and harmed is one signal). Their parties stay what they were.
    pub fn edit_signals<T: Signal>(&mut self, edit: impl FnMut(&mut T)) {
        let kind = self.schema.signal_index::<T>() as u16;
        self.signals.edit(kind, edit);
    }

    /// Every signal the last tick emitted, in order.
    pub fn signals(&self) -> &Signals {
        &self.signals
    }

    /// Forget the signals held and start those of the tick the world is at (each step does).
    pub fn begin_signals(&mut self) {
        self.signals.begin(self.tick);
    }

    // ---- resources: components of the world entity -----------------------------------------

    pub fn insert_resource<T: Component>(&mut self, value: T) {
        self.column_mut::<T>().insert(EntityId::WORLD, value);
    }

    /// [`World::put`] of a resource: the world is written only where it holds none or another.
    pub fn put_resource<T: Component>(&mut self, value: T) -> bool {
        self.put(EntityId::WORLD, value)
    }

    pub fn resource<T: Component>(&self) -> &T {
        self.get::<T>(EntityId::WORLD).unwrap_or_else(|| panic!("resource `{}` is not in the world", T::NAME))
    }

    pub fn resource_mut<T: Component>(&mut self) -> &mut T {
        self.get_mut::<T>(EntityId::WORLD).unwrap_or_else(|| panic!("resource `{}` is not in the world", T::NAME))
    }

    // ---- queries ----------------------------------------------------------------------------

    /// Every entity with `T`, in id order.
    pub fn iter<T: Component>(&self) -> Iter<'_, T> {
        let column = self.column::<T>();
        let rows = column.rows();
        Iter {
            inner: rows.ids.iter().copied().zip(column.data().iter()),
            gone: rows.dirty().then_some(rows),
            row: 0,
            left: rows.len(),
        }
    }

    /// Every `T` in the world to write, in id order. The column counts as changed whether or not
    /// anything is written, unless it holds nothing.
    pub fn iter_mut<T: Component>(&mut self) -> impl ExactSizeIterator<Item = (EntityId, &mut T)> {
        let (rows, data, stamp) = self.column_mut::<T>().slices_unstamped();
        if rows.ids.len() > usize::from(crate::fault!("kernel.iter_mut_skips_stamp_of_lone_row")) {
            stamp.changed();
        }
        rows.ids.iter().copied().zip(data.iter_mut())
    }

    /// The ids of every entity with `T`. Collect first when the loop body changes the world.
    pub fn ids_with<T: Component>(&self) -> Vec<EntityId> {
        let rows = self.column::<T>().rows();
        if rows.dirty() { rows.alive().collect() } else { rows.ids.clone() }
    }

    pub fn count<T: Component>(&self) -> usize {
        self.column::<T>().len()
    }

    /// Every entity with both `A` and `B`, in id order. Sparse membership intersections are cached.
    pub fn join<A: Component, B: Component>(&self) -> Join<'_, A, B> {
        let (ia, ib) = (self.schema.index_of::<A>(), self.schema.index_of::<B>());
        let (a, b) = (self.column::<A>(), self.column::<B>());
        let (ar, br) = (a.rows(), b.rows());
        let gapless = |rows: &Rows| {
            !rows.dirty()
                && rows.ids.last().zip(rows.ids.first()).is_some_and(|(l, f)| l.0 - f.0 == (rows.ids.len() - 1) as u64)
        };
        let mode = if ar.ids.is_empty() || br.ids.is_empty() {
            JoinMode::Dense { a: 0, b: 0, len: 0 }
        } else if gapless(ar) && gapless(br) {
            let lo = ar.ids[0].max(br.ids[0]);
            let hi = ar.ids[ar.ids.len() - 1].min(br.ids[br.ids.len() - 1]);
            if lo > hi || (crate::fault!("kernel.dense_join_misses_single_overlap") && lo == hi) {
                JoinMode::Dense { a: 0, b: 0, len: 0 }
            } else {
                JoinMode::Dense {
                    a: (lo.0 - ar.ids[0].0) as usize,
                    b: (lo.0 - br.ids[0].0) as usize,
                    len: (hi.0 - lo.0 + 1) as usize,
                }
            }
        } else {
            JoinMode::Cached(self.joins.get((ia, ib), ar, br))
        };
        Join { a: a.data(), b: b.data(), ids: &ar.ids, mode, next: 0 }
    }

    /// Visit every entity with both `A` and `B`, in id order, with mutable access to both.
    ///
    /// Canonical columns with a dense shared range zip slices or index by subtraction. Sparse
    /// intersections reuse a plan containing only row numbers until either layout changes.
    ///
    /// Both columns count as changed once anything is visited, written or not; a join with nothing
    /// in it leaves them as they were.
    pub fn join_mut<A: Component, B: Component>(&mut self, mut visit: impl FnMut(EntityId, &mut A, &mut B)) {
        self.join_written(|id, a, b| {
            visit(id, a, b);
            (true, true)
        });
    }

    /// [`World::join_mut`], where each column only counts as changed if a visit left one of its
    /// values another, to the byte: for a rule that settles values every tick and mostly settles
    /// them where they were. Costs a copy and a comparison of both values a visit.
    pub fn join_amend<A: Component, B: Component>(&mut self, mut visit: impl FnMut(EntityId, &mut A, &mut B)) {
        self.join_written(|id, a, b| {
            let (was_a, was_b) = (*a, *b);
            visit(id, a, b);
            (bytemuck::bytes_of(a) != bytemuck::bytes_of(&was_a), bytemuck::bytes_of(b) != bytemuck::bytes_of(&was_b))
        });
    }

    /// Visit every entity with both `A` and `B`, in id order; a visit says which of the two it
    /// wrote, and a column is stamped if any did.
    fn join_written<A: Component, B: Component>(
        &mut self,
        mut visit: impl FnMut(EntityId, &mut A, &mut B) -> (bool, bool),
    ) {
        let (ia, ib) = (self.schema.index_of::<A>(), self.schema.index_of::<B>());
        let Ok([a, b]) = self.columns.get_disjoint_mut([ia, ib]) else {
            panic!("join_mut::<{}, {}> needs two different components", A::NAME, B::NAME)
        };
        let (a, b): (&mut dyn Any, &mut dyn Any) = (&mut **a, &mut **b);
        let a = a.downcast_mut::<Column<A>>().expect("column type matches schema");
        let b = b.downcast_mut::<Column<B>>().expect("column type matches schema");
        let (a_all, a_values, a_stamp) = a.slices_unstamped();
        let (b_all, b_values, b_stamp) = b.slices_unstamped();
        let (mut a_written, mut b_written) = (false, false);
        let mut visit = |id: EntityId, a: &mut A, b: &mut B| {
            let (wrote_a, wrote_b) = visit(id, a, b);
            a_written |= wrote_a;
            b_written |= wrote_b;
        };
        let (Some(&a_first), Some(&b_first)) = (a_all.ids.first(), b_all.ids.first()) else { return };
        let (a_last, b_last) = (*a_all.ids.last().unwrap(), *b_all.ids.last().unwrap());
        // The rows of each that fall in the ids both cover.
        let (lo, hi) = (a_first.max(b_first), a_last.min(b_last));
        if lo > hi {
            return;
        }
        let a_rows = row_range(a_all, lo, hi);
        let b_rows = row_range(b_all, lo, hi);
        let (a_ids, a_data) = (&a_all.ids[a_rows.clone()], &mut a_values[a_rows]);
        let (b_ids, b_data) = (&b_all.ids[b_rows.clone()], &mut b_values[b_rows]);
        let gapless = |ids: &[EntityId]| ids.is_empty() || ids[ids.len() - 1].0 - ids[0].0 == (ids.len() - 1) as u64;
        match (gapless(a_ids), gapless(b_ids)) {
            // The same ids on both sides, row for row: every id from the first on.
            (true, true) if a_ids.len() == b_ids.len() && a_ids.first() == b_ids.first() => {
                let first = a_ids.first().map_or(0, |id| id.0);
                aligned(first, a_data, b_data, &mut visit);
            }
            (true, _) => {
                let first = a_ids.first().map_or(0, |id| id.0);
                indexed(first, a_data, b_ids, b_data, &mut |id, y, x| visit(id, x, y));
            }
            (_, true) => {
                let first = b_ids.first().map_or(0, |id| id.0);
                indexed(first, b_data, a_ids, a_data, &mut |id, x, y| visit(id, x, y));
            }
            _ => self.joins.get((ia, ib), a_all, b_all).visit_mut(&a_all.ids, a_values, b_values, &mut visit),
        }
        if a_written {
            a_stamp.changed();
        }
        if b_written {
            b_stamp.changed();
        }
    }

    // ---- storage access -------------------------------------------------------------------

    #[inline]
    fn column<T: Component>(&self) -> &Column<T> {
        let index = self.schema.index_of::<T>();
        let column: &dyn Any = &*self.columns[index];
        column.downcast_ref().expect("column type matches schema")
    }

    #[inline]
    fn column_mut<T: Component>(&mut self) -> &mut Column<T> {
        let index = self.schema.index_of::<T>();
        let column: &mut dyn Any = &mut *self.columns[index];
        column.downcast_mut().expect("column type matches schema")
    }
}

/// Visit rows `k` of `a` and `b` together, the entity being `first + k`. Four at a time, so that
/// the visits of neighbouring rows (small plain values side by side) can be done together.
#[inline]
fn aligned<A, B>(first: u64, a: &mut [A], b: &mut [B], visit: &mut impl FnMut(EntityId, &mut A, &mut B)) {
    let mut id = first;
    let ((a4, a_rest), (b4, b_rest)) = (a.as_chunks_mut::<4>(), b.as_chunks_mut::<4>());
    for ([x0, x1, x2, x3], [y0, y1, y2, y3]) in a4.iter_mut().zip(b4) {
        visit(EntityId(id), x0, y0);
        visit(EntityId(id + 1), x1, y1);
        visit(EntityId(id + 2), x2, y2);
        visit(EntityId(id + 3), x3, y3);
        id += 4;
    }
    for (x, y) in a_rest.iter_mut().zip(b_rest) {
        visit(EntityId(id), x, y);
        id += 1;
    }
}

/// Visit every row of `small` (ids `small_ids`) with the row of `dense` (a gapless run of ids from
/// `first`) holding the same id, if any. Eight rows at a time, so their lookups overlap.
#[inline]
fn indexed<S, D>(
    first: u64,
    dense: &mut [D],
    small_ids: &[EntityId],
    small: &mut [S],
    visit: &mut impl FnMut(EntityId, &mut S, &mut D),
) {
    // `small_ids` are sorted: when the first and the last fall in `dense`, every one does, and
    // each row is a subtraction with nothing to check.
    let inside = |id: &EntityId| row_of(*id, first).is_some_and(|row| row < dense.len());
    if !(small_ids.first().is_none_or(inside) && small_ids.last().is_none_or(inside)) {
        for (&id, y) in small_ids.iter().zip(small.iter_mut()) {
            if let Some(x) = row_of(id, first).and_then(|row| dense.get_mut(row)) {
                visit(id, y, x);
            }
        }
        return;
    }
    let mut one = |id: EntityId, y: &mut S| visit(id, y, &mut dense[(id.0 - first) as usize]);
    let ((ids8, ids_rest), (small8, small_rest)) = (small_ids.as_chunks::<8>(), small.as_chunks_mut::<8>());
    for (ids, ys) in ids8.iter().zip(small8) {
        for (&id, y) in ids.iter().zip(ys) {
            one(id, y);
        }
    }
    for (&id, y) in ids_rest.iter().zip(small_rest) {
        one(id, y);
    }
}

/// The row of `id` in a gapless run of ids starting at `first` (if `id` is at or after it).
#[inline]
fn row_of(id: EntityId, first: u64) -> Option<usize> {
    id.0.checked_sub(first).and_then(|k| usize::try_from(k).ok())
}

/// The rows of `rows` (nothing gone) whose ids are in `lo..=hi`.
fn row_range(rows: &Rows, lo: EntityId, hi: EntityId) -> std::ops::Range<usize> {
    let ranks = rows.ranks();
    ranks.before(lo)..ranks.before(hi) + usize::from(ranks.row(hi).is_some())
}

/// One component of a world, by entity id ([`World::lookup`]).
pub struct Lookup<'w, T> {
    rows: &'w Rows,
    data: &'w [T],
    /// Where most ids are found ([`Ranks::near`]).
    words: &'w [Word],
    base: u64,
    /// Whether an id not found there is nowhere, and none found is gone.
    whole: bool,
    /// The first id, when the column holds every id from it on (and nothing is gone).
    first: Option<u64>,
}

impl<'w, T: Component> Lookup<'w, T> {
    #[inline(always)]
    pub fn get(&self, id: EntityId) -> Option<&'w T> {
        match self.first {
            Some(first) => usize::try_from(id.0.wrapping_sub(first)).ok().and_then(|row| self.data.get(row)),
            None => {
                let at = (id.0 / 64).wrapping_sub(self.base);
                if self.whole && at < self.words.len() as u64 {
                    let (word, bit) = (self.words[at as usize], 1 << (id.0 % 64));
                    return (word.held & bit != 0).then(|| &self.data[word.row(bit)]);
                }
                self.rows.position(id).map(|row| &self.data[row])
            }
        }
    }

    pub fn contains(&self, id: EntityId) -> bool {
        self.rows.position(id).is_some()
    }

    /// How many entities have `T`.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<T> Clone for Lookup<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Lookup<'_, T> {}

/// Iterator returned by [`World::iter`]: every entity with a component, in id order.
pub struct Iter<'w, T> {
    inner: Zip<Copied<slice::Iter<'w, EntityId>>, slice::Iter<'w, T>>,
    /// The column's rows, when some are gone (to skip them).
    gone: Option<&'w Rows>,
    row: usize,
    left: usize,
}

impl<'w, T> Iterator for Iter<'w, T> {
    type Item = (EntityId, &'w T);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let item = self.inner.next()?;
            let row = self.row;
            self.row += 1;
            if self.gone.is_some_and(|rows| rows.is_gone(row)) {
                continue;
            }
            self.left -= 1;
            return Some(item);
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl<T> ExactSizeIterator for Iter<'_, T> {}

/// Iterator returned by [`World::join`]. Dense columns zip slices; sparse columns reuse
/// their row intersection until membership changes. Every path retains ascending entity IDs.
pub struct Join<'w, A, B> {
    a: &'w [A],
    b: &'w [B],
    ids: &'w [EntityId],
    mode: JoinMode,
    next: usize,
}

enum JoinMode {
    Dense { a: usize, b: usize, len: usize },
    Cached(Arc<Matches>),
}

impl<'w, A: Component, B: Component> Iterator for Join<'w, A, B> {
    type Item = (EntityId, &'w A, &'w B);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let (i, j) = match &self.mode {
            JoinMode::Dense { a, b, len } => {
                if self.next >= *len {
                    return None;
                }
                (a + self.next, b + self.next)
            }
            JoinMode::Cached(plan) => {
                let &[a, b] = plan.pairs.get(self.next)?;
                (a as usize, b as usize)
            }
        };
        self.next += 1;
        Some((self.ids[i], &self.a[i], &self.b[j]))
    }

    #[inline]
    fn fold<S, F: FnMut(S, Self::Item) -> S>(self, mut acc: S, mut f: F) -> S {
        match &self.mode {
            JoinMode::Dense { a, b, len } => {
                for ((&id, x), y) in self.ids[a + self.next..a + len]
                    .iter()
                    .zip(&self.a[a + self.next..a + len])
                    .zip(&self.b[b + self.next..b + len])
                {
                    acc = f(acc, (id, x, y));
                }
            }
            JoinMode::Cached(plan) if self.next == 0 && !plan.stripes.is_empty() => {
                for stripe in &plan.stripes {
                    let (ar, br, da, db, len) = stripe.ranges();
                    for ((ids, a), b) in self.ids[ar.clone()]
                        .chunks_exact(da)
                        .zip(self.a[ar.clone()].chunks_exact(da))
                        .zip(self.b[br.clone()].chunks_exact(db))
                    {
                        acc = fold_run(acc, &ids[..len], &a[..len], &b[..len], &mut f);
                    }
                    acc = fold_run(
                        acc,
                        &self.ids[ar.end..ar.end + len],
                        &self.a[ar.end..ar.end + len],
                        &self.b[br.end..br.end + len],
                        &mut f,
                    );
                }
            }
            JoinMode::Cached(plan) => {
                for &[i, j] in &plan.pairs[self.next..] {
                    let (i, j) = (i as usize, j as usize);
                    acc = f(acc, (self.ids[i], &self.a[i], &self.b[j]));
                }
            }
        }
        acc
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = match &self.mode {
            JoinMode::Dense { len, .. } => *len,
            JoinMode::Cached(plan) => plan.pairs.len(),
        } - self.next;
        (len, Some(len))
    }
}

impl<A: Component, B: Component> ExactSizeIterator for Join<'_, A, B> {}
