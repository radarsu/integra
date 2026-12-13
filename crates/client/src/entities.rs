//! What presentation keeps per entity: [`EntityMap`], kept while its entity is there, forgotten
//! with it, and all of it forgotten when another world comes.
//!
//! What a client draws or plays keeps state per entity from frame to frame (an animation's place,
//! a trail's points, a sound's channel), and every such map has the same life: an entry made the
//! first time its entity is seen, dropped once the entity is gone from the worlds drawn, and all
//! of them dropped when another world comes (a move to another partition, a screening, a replay
//! sought elsewhere), whose ids mean nothing here. That life is kept here once:
//!
//! - **A [`Presence`]** is a frame's answer to "is it there": the worlds drawn (the predicted
//!   present and the timeline's newest sample) and the **era**, a number the driver moves on
//!   whenever another world comes (a move, a screening, a timeline started over).
//! - **An [`EntityMap`] sweeps itself** against a presence ([`EntityMap::sweep`]): everything is
//!   dropped when the era moved on, and every entry whose entity is in no world drawn is dropped
//!   (each looked up in the worlds' entity sets: what the map holds, never what the world holds);
//!   [`EntityMap::entry`] makes an entry the first time an entity is seen.
//! - **What a feature keeps of a world but not per entity** (bursts going off, a field's cache) is
//!   a [`PerWorld`]: its value made anew whenever the era moves on.
//!
//! So nothing has to be told that another world came: a map is swept, and it knows.

use std::collections::BTreeMap;

use integra_kernel::{EntityId, World};

/// What a frame draws from, for the maps kept per entity to sweep against (see the [module
/// docs](self)).
#[derive(Clone, Copy)]
pub struct Presence<'a> {
    era: u64,
    worlds: [Option<&'a World>; 2],
}

impl<'a> Presence<'a> {
    /// The worlds drawn in `era`.
    pub fn new(era: u64, worlds: [Option<&'a World>; 2]) -> Presence<'a> {
        Presence { era, worlds }
    }

    /// Nothing drawn, in `era` (no session: nothing is kept).
    pub fn nothing(era: u64) -> Presence<'static> {
        Presence { era, worlds: [None, None] }
    }

    pub fn era(&self) -> u64 {
        self.era
    }

    /// Whether `id` is in a world drawn.
    pub fn contains(&self, id: EntityId) -> bool {
        self.worlds.iter().flatten().any(|w| w.contains(id))
    }
}

/// Presentation's state per entity (see the [module docs](self)), in id order.
#[derive(Clone, Debug)]
pub struct EntityMap<T> {
    era: Option<u64>,
    rows: BTreeMap<EntityId, T>,
}

impl<T> Default for EntityMap<T> {
    fn default() -> Self {
        EntityMap::new()
    }
}

impl<T> EntityMap<T> {
    pub const fn new() -> EntityMap<T> {
        EntityMap { era: None, rows: BTreeMap::new() }
    }

    /// Bring it up to `presence`: everything dropped if the era moved on since the last sweep,
    /// then every entry whose entity is in no world drawn. Returns itself, to use at once.
    pub fn sweep(&mut self, presence: &Presence<'_>) -> &mut Self {
        if self.era != Some(presence.era) {
            self.rows.clear();
            self.era = Some(presence.era);
        }
        self.rows.retain(|id, _| presence.contains(*id));
        self
    }

    /// `id`'s entry, made by `first` the first time it is seen.
    pub fn entry(&mut self, id: EntityId, first: impl FnOnce() -> T) -> &mut T {
        self.rows.entry(id).or_insert_with(first)
    }

    pub fn get(&self, id: EntityId) -> Option<&T> {
        self.rows.get(&id)
    }

    pub fn get_mut(&mut self, id: EntityId) -> Option<&mut T> {
        self.rows.get_mut(&id)
    }

    /// Set `id`'s entry, returning the one it had.
    pub fn insert(&mut self, id: EntityId, value: T) -> Option<T> {
        self.rows.insert(id, value)
    }

    pub fn remove(&mut self, id: EntityId) -> Option<T> {
        self.rows.remove(&id)
    }

    pub fn contains(&self, id: EntityId) -> bool {
        self.rows.contains_key(&id)
    }

    /// Keep only the entries `keep` says (beyond what a sweep drops: those not drawn this frame,
    /// say).
    pub fn retain(&mut self, mut keep: impl FnMut(EntityId, &mut T) -> bool) {
        self.rows.retain(|id, value| keep(*id, value));
    }

    pub fn clear(&mut self) {
        self.rows.clear();
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (EntityId, &T)> {
        self.rows.iter().map(|(id, value)| (*id, value))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (EntityId, &mut T)> {
        self.rows.iter_mut().map(|(id, value)| (*id, value))
    }

    pub fn keys(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.rows.keys().copied()
    }

    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.rows.values()
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.rows.values_mut()
    }
}

/// What a feature keeps of a world but not per entity, made anew (`Default`) whenever another
/// world comes (see the [module docs](self)).
#[derive(Clone, Debug, Default)]
pub struct PerWorld<T> {
    era: Option<u64>,
    value: T,
}

impl<T: Default> PerWorld<T> {
    /// Its value in `presence`'s era: made anew if the era moved on since it was last asked.
    pub fn at(&mut self, presence: &Presence<'_>) -> &mut T {
        if self.era != Some(presence.era) {
            self.value = T::default();
            self.era = Some(presence.era);
        }
        &mut self.value
    }

    /// Its value as it stands, whatever the era (to read between frames).
    pub fn get(&self) -> &T {
        &self.value
    }
}
