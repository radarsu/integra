//! What a model instance hands the renderer frame after frame without copying it: its skinning
//! matrices and its posed cloth ([`Shared`]), and its material tints, held inline ([`Tints`]).

use std::fmt;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::MAX_MATERIALS;

/// Every [`Shared`] write takes the next stamp: no two contents ever share one.
static STAMPS: AtomicU64 = AtomicU64::new(1);

/// A run of values an instance keeps from frame to frame and hands the renderer by reference
/// (cloning it is a reference count, not a copy), with a stamp that changes whenever its contents
/// do: the renderer uploads what it holds a copy of on the GPU (posed cloth) only when the stamp
/// is new. A figure drawn as it was last posed hands over the same contents again, uploaded once.
///
/// Written in place ([`Shared::rewrite`]) while nothing else holds it (the frame handed it has
/// been drawn and dropped); otherwise the writer gets a fresh buffer and whoever holds the old
/// one keeps it as it was.
pub struct Shared<T> {
    data: Option<Arc<Vec<T>>>,
    stamp: u64,
}

impl<T> Shared<T> {
    /// Nothing (an unposed model's bones, cloth that is skinned).
    pub const EMPTY: Shared<T> = Shared { data: None, stamp: 0 };

    /// What it holds now.
    pub fn as_slice(&self) -> &[T] {
        self.data.as_deref().map_or(&[], Vec::as_slice)
    }

    /// Changes whenever its contents do (0: never written); equal stamps, equal contents.
    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    /// Its contents emptied, to be written anew: in place where nothing else holds them, else in a
    /// buffer of the same capacity. Takes a new stamp.
    pub fn rewrite(&mut self) -> &mut Vec<T> {
        self.stamp = STAMPS.fetch_add(1, Ordering::Relaxed);
        if !self.data.as_mut().is_some_and(|d| Arc::get_mut(d).is_some()) {
            let capacity = self.data.as_ref().map_or(0, |d| d.capacity());
            self.data = Some(Arc::new(Vec::with_capacity(capacity)));
        }
        let data = self.data.as_mut().and_then(Arc::get_mut).expect("held by nothing else");
        data.clear();
        data
    }

    /// Emptied, keeping nothing (and a new stamp).
    pub fn clear(&mut self) {
        *self = Shared::EMPTY;
    }
}

impl<T> From<Vec<T>> for Shared<T> {
    fn from(data: Vec<T>) -> Shared<T> {
        Shared { data: Some(Arc::new(data)), stamp: STAMPS.fetch_add(1, Ordering::Relaxed) }
    }
}

impl<T: Clone> From<&[T]> for Shared<T> {
    fn from(data: &[T]) -> Shared<T> {
        Shared::from(data.to_vec())
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Shared<T> {
        Shared { data: self.data.clone(), stamp: self.stamp }
    }
}

impl<T> Default for Shared<T> {
    fn default() -> Shared<T> {
        Shared::EMPTY
    }
}

impl<T> Deref for Shared<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Shared<T>) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<T: fmt::Debug> fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shared").field("stamp", &self.stamp).field("len", &self.len()).finish()
    }
}

/// A model instance's material colour overrides, `(material index, linear RGB)`, held inline: at
/// most one per material ([`MAX_MATERIALS`]), so building an instance allocates nothing.
#[derive(Clone, Copy)]
pub struct Tints {
    len: u8,
    items: [(u8, [f32; 3]); MAX_MATERIALS],
}

impl Tints {
    /// No tints: the model's own colours.
    pub const NONE: Tints = Tints { len: 0, items: [(0, [0.0; 3]); MAX_MATERIALS] };

    /// Material `material` tinted `colour`.
    pub fn one(material: u8, colour: [f32; 3]) -> Tints {
        let mut tints = Tints::NONE;
        tints.push(material, colour);
        tints
    }

    /// Tint `material` `colour` as well (after the others: a later tint of a material wins).
    /// Panics past [`MAX_MATERIALS`] of them: more than a model has materials.
    pub fn push(&mut self, material: u8, colour: [f32; 3]) {
        assert!((self.len as usize) < MAX_MATERIALS, "at most {MAX_MATERIALS} tints (one per material)");
        self.items[self.len as usize] = (material, colour);
        self.len += 1;
    }
}

impl Default for Tints {
    fn default() -> Tints {
        Tints::NONE
    }
}

impl Deref for Tints {
    type Target = [(u8, [f32; 3])];
    fn deref(&self) -> &[(u8, [f32; 3])] {
        &self.items[..self.len as usize]
    }
}

impl PartialEq for Tints {
    fn eq(&self, other: &Tints) -> bool {
        **self == **other
    }
}

impl fmt::Debug for Tints {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl Extend<(u8, [f32; 3])> for Tints {
    fn extend<I: IntoIterator<Item = (u8, [f32; 3])>>(&mut self, items: I) {
        for (material, colour) in items {
            self.push(material, colour);
        }
    }
}

impl FromIterator<(u8, [f32; 3])> for Tints {
    fn from_iter<I: IntoIterator<Item = (u8, [f32; 3])>>(items: I) -> Tints {
        let mut tints = Tints::NONE;
        tints.extend(items);
        tints
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rewrite_reuses_its_buffer_unless_another_holds_it_and_always_takes_a_new_stamp() {
        let mut bones: Shared<u32> = Shared::EMPTY;
        assert_eq!((bones.len(), bones.stamp()), (0, 0));
        bones.rewrite().extend([1, 2, 3]);
        let (first, at) = (bones.stamp(), bones.as_ptr());
        bones.rewrite().extend([4, 5, 6]);
        assert_ne!(bones.stamp(), first);
        assert_eq!(bones.as_ptr(), at, "rewritten in place: nothing else held it");
        let drawn = bones.clone();
        assert_eq!(drawn.stamp(), bones.stamp(), "a clone is the same contents");
        bones.rewrite().extend([7, 8, 9]);
        assert_eq!(&*drawn, &[4, 5, 6], "what was handed over stays as it was");
        assert_eq!(&*bones, &[7, 8, 9]);
        assert_ne!(drawn.stamp(), bones.stamp());
    }

    #[test]
    fn tints_hold_one_per_material_inline() {
        let mut tints: Tints = [(1, [0.5; 3]), (3, [1.0, 0.0, 0.0])].into_iter().collect();
        tints.push(4, [0.0; 3]);
        assert_eq!(&*tints, &[(1, [0.5; 3]), (3, [1.0, 0.0, 0.0]), (4, [0.0; 3])]);
        assert_eq!(Tints::one(2, [1.0; 3]).len(), 1);
        assert!(Tints::NONE.is_empty());
    }
}
