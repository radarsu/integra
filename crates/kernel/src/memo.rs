//! Values that are a pure function of a key, kept by key for the whole process ([`Memo`]).
//!
//! Some things rules work out are the same wherever the same key is asked for: a generated map
//! for its seed, an index of a world's solids for the stamps of the columns they are made from
//! ([`World::stamps`]: equal stamps, equal contents, in any world of the process). Kept by key, not
//! by world, what one world worked out serves every copy of it too (a fork, a client's prediction,
//! a timeline's state), each of which starts with nothing of its own ([`World::derived`]). None of
//! it is state: a value is a pure function of its key, so a process that never kept one makes
//! exactly what one that did hands over.
//!
//! A memo keeps the last `capacity` values, and grows when that is too few. A server steps every
//! partition it hosts each tick, each asking for its own: with more keys in use than a memo keeps,
//! a plain LRU drops each one just before it is asked for again and makes every value again every
//! tick. So a memo remembers the keys it dropped lately (as many as it could grow to keep), and
//! one asked for again among them is the sign it keeps too few: it keeps one more (up to
//! [`MAX_GROWTH`] more).
//!
//! A value is made outside the memo's lock: one being made holds up only those asking for that
//! same key, who wait for it and are handed the same value, never those asking for values already
//! kept. A slot evicted while its value is being made is held by a weak reference while anyone
//! waits on it, so asking for its key again joins the same making.
//!
//! Asked through a world ([`Memo::of`]), the value is also kept with that world, the last one of
//! each memo ([`World::derived`]): what a tick asks for many times over is found there under the
//! world's own lock rather than the process's, and a world's own value is never lost to other
//! worlds' keys, however many partitions a process steps.

use std::any::Any;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use crate::world::World;

/// How many more values than its capacity a memo grows to keep, at most, while it thrashes.
pub const MAX_GROWTH: usize = 60;

/// The last `capacity` values by key (more while too few are kept), most recently used last.
/// See the [module docs](self).
pub struct Memo<K, V> {
    capacity: usize,
    /// This memo's number, given the first time it is asked through a world (0: not yet): what a
    /// world keeps its last value of this memo under ([`Memo::of`]). Never reused.
    id: AtomicU64,
    /// How many values [`Memo::replace`] replaced: a world's value of this memo kept before the
    /// last replacement is not handed out.
    replaced: AtomicU64,
    state: Mutex<State<K, V>>,
}

/// Where a key's value is made once and found by whoever asks for it.
type Slot<V> = Arc<OnceLock<V>>;

struct State<K, V> {
    /// Keys and their values, made or being made; most recently used last.
    entries: Vec<(K, Slot<V>)>,
    /// Evicted slots still held by someone making or awaiting their value: asking for their key
    /// again joins that making, without keeping a value past the memo's bound.
    in_flight: Vec<(K, Weak<OnceLock<V>>)>,
    /// Keys dropped lately, oldest first: one asked for again means the memo keeps too few.
    dropped: Vec<K>,
    /// How many more than `capacity` it keeps now.
    grown: usize,
}

/// The numbers memos are given ([`Memo::id`]).
static MEMOS: AtomicU64 = AtomicU64::new(1);

impl<K, V> Memo<K, V> {
    /// A memo keeping the last `capacity` values (at least one), more while it thrashes.
    pub const fn new(capacity: usize) -> Self {
        Memo {
            capacity,
            id: AtomicU64::new(0),
            replaced: AtomicU64::new(0),
            state: Mutex::new(State { entries: Vec::new(), in_flight: Vec::new(), dropped: Vec::new(), grown: 0 }),
        }
    }
}

impl<K: Eq + Clone + Send + Sync + 'static, V: Clone + Send + Sync + 'static> Memo<K, V> {
    fn state(&self) -> MutexGuard<'_, State<K, V>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many values it keeps now (`capacity`, more once it has grown).
    pub fn kept(&self) -> usize {
        self.capacity.max(1) + self.state().grown
    }

    /// Whether the value for `key` is made and kept ([`Memo::get`] hands it over at once). Asking
    /// does not count as a use.
    pub fn holds(&self, key: &K) -> bool {
        self.peek(key).is_some()
    }

    /// The value for `key` if it is made and kept, without making it: for one question in a tick
    /// that may have changed what it is made from, cheaper asked of the world itself than of a
    /// value made for it. Asking does not count as a use.
    pub fn peek(&self, key: &K) -> Option<V> {
        self.state().entries.iter().rev().find(|(k, _)| k == key).and_then(|(_, slot)| slot.get().cloned())
    }

    /// The value for `key`, made by `make` if it is not kept. `make` must be a pure function of
    /// `key`. Concurrent askers for one key wait for one making; askers for other keys do not
    /// wait for it.
    pub fn get(&self, key: K, make: impl FnOnce() -> V) -> V {
        self.get_keeping(key, make, |_| true)
    }

    /// [`Memo::get`], keeping a value made now only if `keep` says so: one made from something
    /// that may change with nothing in its key saying so (a page still on its way) is handed over
    /// and made again for whoever asks next. `keep` must be a pure function of the value.
    pub fn get_keeping(&self, key: K, make: impl FnOnce() -> V, keep: impl Fn(&V) -> bool) -> V {
        let slot = self.state().slot(key, self.capacity.max(1));
        let mut made = false;
        let value = slot
            .get_or_init(|| {
                made = true;
                make()
            })
            .clone();
        if made && !keep(&value) {
            let mut state = self.state();
            state.entries.retain(|(_, s)| !Arc::ptr_eq(s, &slot));
            state.in_flight.retain(|(_, s)| !std::ptr::eq(s.as_ptr(), Arc::as_ptr(&slot)));
        }
        value
    }

    /// Keep `value` for `key` in place of whatever is kept for it (made the most recently used),
    /// and hand it over: a value equal to the one kept for every use but one the kept value cannot
    /// serve (a map handed over without what only its maker has, replaced by one made whole).
    pub fn replace(&self, key: K, value: V) -> V {
        let mut state = self.state();
        state.entries.retain(|(k, _)| *k != key);
        state.in_flight.retain(|(k, _)| *k != key);
        let slot = state.slot(key, self.capacity.max(1));
        self.replaced.fetch_add(u64::from(!crate::fault!("kernel.memo_replace_keeps_world_values")), Ordering::Release);
        assert!(slot.set(value.clone()).is_ok(), "a slot made anew is empty");
        value
    }

    /// The newest of the last `newest` values kept that `matching` accepts, if any: a value made
    /// for another key that serves this one as well (what a changed column was made into is what
    /// it was before), found before making it anew.
    pub fn find(&self, newest: usize, mut matching: impl FnMut(&V) -> bool) -> Option<V> {
        let state = self.state();
        state.entries.iter().rev().take(newest).filter_map(|(_, slot)| slot.get()).find(|v| matching(v)).cloned()
    }

    /// [`Memo::get`] for something worked out from `world`: first from what `world` keeps of
    /// this memo (the value it was last handed, if `key` is that one's), else from the memo, and
    /// kept with `world` from then on ([`World::derived`]), so that no other world's keys evict
    /// it while the world asks for the same one.
    pub fn of(&self, world: &World, key: K, make: impl FnOnce() -> V) -> V {
        self.of_keeping(world, key, make, |_| true)
    }

    /// [`Memo::of`], keeping a value (in the memo and with the world) only if `keep` says so
    /// ([`Memo::get_keeping`]).
    pub fn of_keeping(&self, world: &World, key: K, make: impl FnOnce() -> V, keep: impl Fn(&V) -> bool) -> V {
        let (memo, replaced) = (self.id(), self.replaced.load(Ordering::Acquire));
        let recalled = world.derived.get_ref::<Recalled>();
        if let Some(value) = recalled.get(memo, replaced, &key) {
            return value;
        }
        let value = self.get_keeping(key.clone(), make, &keep);
        if keep(&value) {
            recalled.put(memo, replaced, key, value.clone());
        }
        value
    }

    /// [`Memo::peek`] for something worked out from `world`: what `world` keeps of this memo if
    /// it is `key`'s, else what the memo keeps.
    pub fn peek_of(&self, world: &World, key: &K) -> Option<V> {
        let (memo, replaced) = (self.id(), self.replaced.load(Ordering::Acquire));
        world.derived.get_ref::<Recalled>().get(memo, replaced, key).or_else(|| self.peek(key))
    }

    /// The value `world` was last handed through [`Memo::of`], whatever its key: what a value made
    /// anew for the world may be made from, or be (an index whose columns changed but not what
    /// it indexes). None if it was handed none (a clone starts with none).
    pub fn last_of(&self, world: &World) -> Option<V> {
        let (memo, replaced) = (self.id(), self.replaced.load(Ordering::Acquire));
        world.derived.get_ref::<Recalled>().last::<K, V>(memo, replaced)
    }

    /// This memo's number ([`Memo::id`]), given now if it has none.
    fn id(&self) -> u64 {
        let id = self.id.load(Ordering::Relaxed);
        if id != 0 {
            return id;
        }
        let fresh = MEMOS.fetch_add(1, Ordering::Relaxed);
        match self.id.compare_exchange(0, fresh, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => fresh,
            Err(won) => won,
        }
    }
}

impl<K: Eq + Clone, V> State<K, V> {
    /// The slot for `key`, made the most recently used: kept, or new (dropping the least
    /// recently used beyond what it keeps).
    fn slot(&mut self, key: K, capacity: usize) -> Slot<V> {
        if let Some(i) = self.entries.iter().rposition(|(k, _)| *k == key) {
            let last = self.entries.len() - 1;
            if i != last {
                let entry = self.entries.remove(i);
                self.entries.push(entry);
            }
            return self.entries[last].1.clone();
        }
        if let Some(i) = self.dropped.iter().position(|k| *k == key) {
            self.dropped.remove(i);
            self.grown = (self.grown + 1).min(MAX_GROWTH);
        }
        self.in_flight.retain(|(_, slot)| slot.strong_count() > 0);
        let pending = self.in_flight.iter().position(|(k, _)| *k == key);
        let slot = pending.and_then(|i| self.in_flight.swap_remove(i).1.upgrade()).unwrap_or_default();
        let keep = capacity + self.grown;
        while self.entries.len() >= keep + usize::from(crate::fault!("kernel.memo_keeps_one_too_many")) {
            let (gone, evicted) = self.entries.remove(0);
            if Arc::strong_count(&evicted) > 1 {
                self.in_flight.push((gone.clone(), Arc::downgrade(&evicted)));
            }
            self.dropped.push(gone);
        }
        // As many keys as it could grow to keep: a key coming round again among that many is one
        // it would keep, had it room.
        let excess = self.dropped.len().saturating_sub(capacity + MAX_GROWTH);
        self.dropped.drain(..excess);
        self.entries.push((key, slot.clone()));
        slot
    }
}

/// What a world keeps of the memos asked through it ([`Memo::of`]): the last key and value of
/// each, by memo. As many as memos were asked through it; held with the world
/// ([`World::derived`]), so a clone starts with none.
#[derive(Default)]
pub(crate) struct Recalled(Mutex<Vec<Recall>>);

struct Recall {
    memo: u64,
    /// The memo's [`Memo::replaced`] when it was kept.
    replaced: u64,
    /// `(K, V)`.
    kept: Box<dyn Any + Send + Sync>,
}

impl Recalled {
    fn get<K: Eq + 'static, V: Clone + 'static>(&self, memo: u64, replaced: u64, key: &K) -> Option<V> {
        let recalls = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let recall = recalls.iter().find(|r| r.memo == memo).filter(|r| r.replaced == replaced)?;
        let (k, v) = recall.kept.downcast_ref::<(K, V)>().expect("kept under its own memo's types");
        (k == key).then(|| v.clone())
    }

    fn last<K: 'static, V: Clone + 'static>(&self, memo: u64, replaced: u64) -> Option<V> {
        let recalls = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let recall = recalls.iter().find(|r| r.memo == memo).filter(|r| r.replaced == replaced)?;
        Some(recall.kept.downcast_ref::<(K, V)>().expect("kept under its own memo's types").1.clone())
    }

    fn put<K: Send + Sync + 'static, V: Send + Sync + 'static>(&self, memo: u64, replaced: u64, key: K, value: V) {
        let mut recalls = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match recalls.iter_mut().find(|r| r.memo == memo) {
            Some(recall) => {
                recall.replaced = replaced;
                *recall.kept.downcast_mut::<(K, V)>().expect("kept under its own memo's types") = (key, value);
            }
            None => recalls.push(Recall { memo, replaced, kept: Box::new((key, value)) }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::{Component, Schema};
    use crate::view::View;
    use std::sync::atomic::AtomicUsize;

    #[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable, serde::Serialize, serde::Deserialize)]
    #[repr(C)]
    struct A(u32);
    impl Component for A {
        const NAME: &'static str = "test.memo.A";
    }

    fn world() -> World {
        World::new(Arc::new(Schema::builder().component::<A>(View::Always).build()))
    }

    /// Asking for more keys in turn than a memo keeps grows it until it keeps them all: no key is
    /// made again every round.
    #[test]
    fn a_memo_asked_round_more_keys_than_it_keeps_grows_to_keep_them() {
        let memo: Memo<u64, u64> = Memo::new(2);
        let made = AtomicUsize::new(0);
        for _ in 0..20 {
            for key in 0..5u64 {
                assert_eq!(
                    memo.get(key, || {
                        made.fetch_add(1, Ordering::Relaxed);
                        key * 10
                    }),
                    key * 10
                );
            }
        }
        assert!(memo.kept() >= 5, "grew to {}", memo.kept());
        assert!(made.load(Ordering::Relaxed) < 20, "made {} times", made.load(Ordering::Relaxed));
        // Fifty keys round a memo keeping one: grown to keep them all, then making none.
        let wide: Memo<u64, u64> = Memo::new(1);
        let made = AtomicUsize::new(0);
        for round in 0..60 {
            let before = made.load(Ordering::Relaxed);
            for key in 0..50u64 {
                wide.get(key, || {
                    made.fetch_add(1, Ordering::Relaxed);
                    key
                });
            }
            if round >= 50 {
                assert_eq!(made.load(Ordering::Relaxed), before, "round {round} made some again");
            }
        }
        assert!(wide.kept() >= 50);
        // Grown no further than it may.
        for _ in 0..5 {
            for key in 0..100u64 {
                wide.get(key, || key);
            }
        }
        assert_eq!(wide.kept(), 1 + MAX_GROWTH);
    }

    /// Sixteen threads asking for one key at once make it once and are handed the same value.
    #[test]
    fn askers_for_one_key_at_once_wait_for_one_making() {
        let memo: Memo<u64, Arc<u64>> = Memo::new(4);
        let made = AtomicUsize::new(0);
        let got: Vec<Arc<u64>> = std::thread::scope(|scope| {
            let asking: Vec<_> = (0..16)
                .map(|_| {
                    scope.spawn(|| {
                        memo.get(7, || {
                            made.fetch_add(1, Ordering::Relaxed);
                            std::thread::sleep(std::time::Duration::from_millis(20));
                            Arc::new(70)
                        })
                    })
                })
                .collect();
            asking.into_iter().map(|a| a.join().unwrap()).collect()
        });
        assert_eq!(made.load(Ordering::Relaxed), 1);
        assert!(got.iter().all(|g| Arc::ptr_eq(g, &got[0])));
    }

    /// A value `keep` refuses is handed over and made again next time; `peek` and `holds` never
    /// make one; `replace` puts another in its place.
    #[test]
    fn a_value_not_kept_is_made_again_and_peeking_makes_none() {
        let memo: Memo<u64, u64> = Memo::new(4);
        let made = AtomicUsize::new(0);
        let make = || {
            made.fetch_add(1, Ordering::Relaxed);
            5
        };
        assert_eq!(memo.get_keeping(1, make, |_| false), 5);
        assert_eq!(memo.get_keeping(1, make, |_| false), 5);
        assert_eq!(made.load(Ordering::Relaxed), 2);
        assert!(!memo.holds(&1) && memo.peek(&1).is_none());
        assert_eq!(memo.get(1, make), 5);
        assert_eq!(memo.peek(&1), Some(5));
        assert_eq!(made.load(Ordering::Relaxed), 3);
        assert_eq!(memo.replace(1, 6), 6);
        assert_eq!(memo.get(1, make), 6);
        assert_eq!(memo.find(4, |&v| v == 6), Some(6));
        assert_eq!(memo.find(4, |&v| v == 5), None);
    }

    /// Asked through a world, a world's own value survives any number of other worlds' keys
    /// asked of a memo keeping one, and a clone of the world finds it in the memo while it is kept.
    #[test]
    fn a_world_keeps_its_own_value_whatever_other_worlds_ask() {
        let memo: Memo<u64, Arc<u64>> = Memo::new(1);
        let made = AtomicUsize::new(0);
        let make = |key: u64| {
            made.fetch_add(1, Ordering::Relaxed);
            Arc::new(key)
        };
        let worlds: Vec<World> = (0..100).map(|_| world()).collect();
        for _ in 0..10 {
            for (key, world) in worlds.iter().enumerate() {
                let key = key as u64;
                assert_eq!(*memo.of(world, key, || make(key)), key);
            }
        }
        assert_eq!(made.load(Ordering::Relaxed), 100, "each world's value made once, for all ten rounds");
        // A clone starts with nothing of its own: it finds what the memo keeps, or makes it.
        let clone = worlds[99].clone();
        assert_eq!(*memo.of(&clone, 99, || make(99)), 99);
        assert_eq!(made.load(Ordering::Relaxed), 100);
        assert_eq!(*memo.of(&clone, 0, || make(0)), 0);
        assert_eq!(made.load(Ordering::Relaxed), 101);
        assert_eq!(memo.peek_of(&worlds[3], &3).as_deref(), Some(&3));
        assert_eq!(memo.peek_of(&worlds[3], &4), None);
        assert_eq!(memo.last_of(&worlds[3]).as_deref(), Some(&3));
        assert_eq!(memo.last_of(&world()), None);
        // A value replaced is not handed out by a world that kept it.
        memo.replace(3, Arc::new(33));
        assert_eq!(*memo.of(&worlds[3], 3, || make(3)), 33);
        // A value not kept is in neither.
        let fleeting: Memo<u64, u64> = Memo::new(4);
        assert_eq!(fleeting.of_keeping(&worlds[0], 1, || 1, |_| false), 1);
        assert_eq!(fleeting.peek_of(&worlds[0], &1), None);
    }
}
