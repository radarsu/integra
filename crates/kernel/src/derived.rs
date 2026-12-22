//! What is worked out from a world and kept with it ([`World::derived`]): never state.
//!
//! Rules work things out from a world that cost more to work out than to keep: what a step that
//! changed nothing was taken from, what the ground is made of now. Such a thing belongs to the
//! world it was worked out from, not to the thread that worked it out: a world is stepped by
//! whichever thread a driver has free, and read by others between its steps (views, tools), so
//! what a thread keeps for itself is found again only when the same thread is given the same
//! world.
//!
//! A world therefore holds one value of each type asked of it, made by `Default` when first
//! asked, and hands out the same one from then on, to any thread. That is all the kernel knows of
//! it. It is in no snapshot, no hash, no view and no inspection; a [clone](World::clone) of the
//! world starts with none (as it starts with no cached join), and a world made a copy of another
//! in its own storage (`Clone::clone_from`) keeps its own.
//!
//! The world changes under what it holds and nothing here is told: a system writes a column, a
//! restore or a `clone_from` makes it another world altogether. So what is kept must say what it
//! was worked out from, exactly (the [stamps](World::column_stamp) of the columns read, or the
//! values themselves), and be used only where that is the same again: then a world stepped with
//! what it holds, with none of it or with half of it is the same world to the bit, which is the
//! one thing asked of whoever keeps anything here. It must also bound itself: it lives as long as
//! the world does.
//!
//! The kernel keeps two things here of its own, for every rule to use. What a thing was worked
//! out from is said by [`World::stamps`], the stamps of a tuple of components' columns, named by
//! type so a key cannot leave out a column it read. And [`World::find_by`] finds an entity by a
//! key worked out from one of its components ([`Keyed`]: a player by their account) through an
//! index kept here, checked against the column only when its stamp moved, made again only when
//! its keys did: answering exactly as a scan in id order does, in a binary search. What is the
//! same for every world asking with one key belongs in a process-wide [`Memo`](crate::Memo),
//! which keeps each world's last value of it here too.

use std::any::{Any, TypeId};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::component::Component;
use crate::id::EntityId;
use crate::world::{Iter, World};

/// What a world holds of what was worked out from it: one value per type, in the order first
/// asked for. Only ever added to, so one is found with no lock taken.
#[derive(Default)]
pub(crate) struct Derived(OnceLock<Box<Kept>>);

struct Kept {
    kind: TypeId,
    what: Arc<dyn Any + Send + Sync>,
    next: OnceLock<Box<Kept>>,
}

impl Derived {
    fn kept<T: Default + Send + Sync + 'static>(&self) -> &Kept {
        let kind = TypeId::of::<T>();
        let mut place = &self.0;
        loop {
            let kept =
                place.get_or_init(|| Box::new(Kept { kind, what: Arc::new(T::default()), next: OnceLock::new() }));
            if kept.kind == kind {
                return kept;
            }
            place = &kept.next;
        }
    }

    fn get<T: Default + Send + Sync + 'static>(&self) -> Arc<T> {
        self.kept::<T>().what.clone().downcast::<T>().expect("kept under its own type")
    }

    /// [`Derived::get`], borrowed for as long as the world is: for the kernel's own, asked many
    /// times a tick (an index, a memo's value), without counting a reference each time.
    pub(crate) fn get_ref<T: Default + Send + Sync + 'static>(&self) -> &T {
        self.kept::<T>().what.downcast_ref::<T>().expect("kept under its own type")
    }
}

impl World {
    /// What this world holds of type `T` (see [`derived`](crate::derived)): made by `Default` the
    /// first time it is asked for, the same one ever after, whichever thread asks. Not state: in
    /// no snapshot or hash, not copied by a clone. `T` is shared by every thread that reads the
    /// world, so it keeps what it holds behind its own lock or atomics, says exactly what each
    /// thing was worked out from ([`World::stamps`]), and bounds how much it keeps.
    pub fn derived<T: Default + Send + Sync + 'static>(&self) -> Arc<T> {
        self.derived.get()
    }

    /// The [stamp](World::column_stamp) of `T`'s column: equal stamps, equal contents, in any
    /// world of the process.
    #[inline]
    pub fn stamp<T: Component>(&self) -> u64 {
        self.column_stamp(self.schema.index_of::<T>())
    }

    /// The [stamps](World::column_stamp) of the columns of `C`, a tuple of components (up to
    /// twelve), in its order: what something worked out from those columns, and nothing else of
    /// the world, is kept under ([`World::derived`], a [`Memo`](crate::Memo)). Naming the
    /// components rather than their columns' places in the schema, a key cannot leave out a
    /// column read, or name one that is not.
    #[inline]
    pub fn stamps<C: Columns>(&self) -> C::Stamps {
        C::stamps(self)
    }

    /// The first entity, in id order, whose `I::Of` has key `key` ([`Keyed`]): what
    /// `world.iter::<I::Of>().find(|(_, v)| I::key(v) == key)` finds, found through an index the
    /// world keeps ([`World::derived`]). The index is checked against the column once its
    /// [stamp](World::stamp) moved (each row's id and key compared, nothing allocated) and made
    /// again only where they changed; a question is then a binary search. A clone starts with no
    /// index and makes its own the first time it is asked.
    pub fn find_by<I: Keyed>(&self, key: I::Key) -> Option<EntityId> {
        let index = self.derived.get_ref::<Index<I>>();
        let mut index = index.0.lock().unwrap_or_else(PoisonError::into_inner);
        let stamp = self.stamp::<I::Of>();
        if index.stamp != stamp {
            index.follow(|| self.iter::<I::Of>(), stamp);
        }
        index.find(key)
    }
}

/// A tuple of components whose columns' stamps a world gives together ([`World::stamps`]).
pub trait Columns {
    /// `[u64; N]`, one stamp per component, in the tuple's order.
    type Stamps: Copy + Eq + std::hash::Hash + std::fmt::Debug + Send + Sync + 'static;
    fn stamps(world: &World) -> Self::Stamps;
}

macro_rules! columns {
    ($n:literal: $($t:ident),+) => {
        impl<$($t: Component),+> Columns for ($($t,)+) {
            type Stamps = [u64; $n];
            #[inline]
            fn stamps(world: &World) -> [u64; $n] {
                [$(world.stamp::<$t>()),+]
            }
        }
    };
}

columns!(1: A);
columns!(2: A, B);
columns!(3: A, B, C);
columns!(4: A, B, C, D);
columns!(5: A, B, C, D, E);
columns!(6: A, B, C, D, E, F);
columns!(7: A, B, C, D, E, F, G);
columns!(8: A, B, C, D, E, F, G, H);
columns!(9: A, B, C, D, E, F, G, H, I);
columns!(10: A, B, C, D, E, F, G, H, I, J);
columns!(11: A, B, C, D, E, F, G, H, I, J, K);
columns!(12: A, B, C, D, E, F, G, H, I, J, K, L);

/// A key an entity is found by, worked out from one of its components ([`World::find_by`]): a
/// player by the account they are played on, a car by its plate. A type of its own per key, so a
/// world keeps one index of each.
pub trait Keyed: 'static {
    /// The component the key is worked out from.
    type Of: Component;
    type Key: Ord + Copy + Send + Sync + 'static;
    fn key(of: &Self::Of) -> Self::Key;
}

/// The index a world keeps for [`World::find_by`] of `I`.
struct Index<I: Keyed>(Mutex<Found<I>>);

impl<I: Keyed> Default for Index<I> {
    fn default() -> Self {
        Index(Mutex::new(Found { stamp: 0, rows: Vec::new(), sorted: Vec::new() }))
    }
}

/// The keys of `I::Of`'s column, as of its stamp `stamp` (0: none yet: no column's stamp is 0).
struct Found<I: Keyed> {
    stamp: u64,
    /// Every row's entity and key, in id order: what the index was made from.
    rows: Vec<(EntityId, I::Key)>,
    /// Each key with the first entity (in id order) holding it, by key.
    sorted: Vec<(I::Key, EntityId)>,
}

impl<I: Keyed> Found<I> {
    /// Brought up to the column `column`, now at stamp `stamp`: as it is where every row has the
    /// id and key it had (a value written but its key not), made again otherwise.
    fn follow<'w>(&mut self, column: impl Fn() -> Iter<'w, I::Of>, stamp: u64) {
        let same = column().len() + usize::from(crate::fault!("kernel.find_by_keeps_removed_tail")) == self.rows.len()
            && column().zip(&self.rows).all(|((e, value), &(was, key))| e == was && I::key(value) == key);
        if !same {
            self.stamp = 0;
            self.rows.clear();
            self.rows.extend(column().map(|(e, value)| (e, I::key(value))));
            self.sorted.clear();
            self.sorted.extend(self.rows.iter().map(|&(e, key)| (key, e)));
            // Stable: of the rows of one key, the first in id order stays first, and is the one kept.
            self.sorted.sort_by_key(|&(key, _)| key);
            self.sorted.dedup_by_key(|&mut (key, _)| key);
        }
        self.stamp = stamp;
    }

    fn find(&self, key: I::Key) -> Option<EntityId> {
        self.sorted.binary_search_by(|(k, _)| k.cmp(&key)).ok().map(|i| self.sorted[i].1)
    }
}
