//! What a client holds of assets it has as they are wanted ([`Residency`]): each asset wanted at
//! the soonest anything wants it, asked for once at that need (and again only when it is wanted
//! sooner than it was asked), held once it has come, let go when nothing wants it.
//!
//! A client that has its heavy assets lazily (a definition's file of sounds, an effect's file,
//! a texture layer, a recording's samples) keeps the same book for each: how soon it is wanted,
//! whether it was asked for at that need, whether it is in. This is that book, whatever the assets
//! are and however they are had: the game says what is wanted ([`Residency::want`], usually as
//! [`Curator`](super::Curator) says), asks the loader for what this says to ([`Residency::ask`],
//! [`Residency::next`]), takes what has come ([`Residency::due`], [`Residency::hold`]), and lets go
//! what is no longer wanted ([`Residency::release`]). A renderer that lost what it held
//! ([`Residency::forget`]) has every asset still wanted asked for again.
//!
//! Nothing here fetches or reads a clock: the asking and the taking are the caller's.

use std::borrow::Borrow;
use std::collections::BTreeMap;

use super::Need;

/// The assets a client has as they are wanted, by key `K`, each held as `V` once it has come (see
/// the [module docs](self)).
#[derive(Clone, Debug)]
pub struct Residency<K, V = ()> {
    entries: BTreeMap<K, Entry<V>>,
    /// Keys wanted sooner since [`Residency::ask`] last ran (each once): those it may have to ask
    /// for.
    fresh: Vec<K>,
}

#[derive(Clone, Debug)]
struct Entry<V> {
    /// The soonest it is wanted.
    need: Need,
    /// The need it was last asked for at (none: not since it was first wanted, or forgotten).
    asked: Option<Need>,
    /// It is among the fresh keys.
    fresh: bool,
    value: Option<V>,
}

impl<V> Entry<V> {
    /// Whether it is to be asked for: not in, and not asked for at its need or sooner.
    fn to_ask(&self) -> bool {
        self.value.is_none() && self.asked.is_none_or(|asked| self.need < asked)
    }
}

impl<K, V> Default for Residency<K, V> {
    fn default() -> Self {
        Residency { entries: BTreeMap::new(), fresh: Vec::new() }
    }
}

impl<K: Ord + Clone, V> Residency<K, V> {
    pub fn new() -> Self {
        Residency::default()
    }

    /// `key` is wanted at `need`, or at the sooner need it is wanted at already. Whether it is to
    /// be asked for now ([`Residency::ask`]): not in, and not asked for at that need or sooner.
    pub fn want(&mut self, key: K, need: Need) -> bool {
        let entry = self.entries.entry(key.clone()).or_insert(Entry { need, asked: None, fresh: false, value: None });
        entry.need = entry.need.min(need);
        let ask = entry.to_ask();
        if ask && !entry.fresh {
            entry.fresh = true;
            self.fresh.push(key);
            // A loader that never asks ([`Residency::next`] alone) and lets go as much as it wants
            // would have keys pile up: those no longer fresh (let go, or asked for) are let go of.
            if self.fresh.len() > 2 * self.entries.len() + 64 {
                let entries = &self.entries;
                self.fresh.retain(|k| entries.get(k).is_some_and(|e| e.fresh));
                self.fresh.sort();
                self.fresh.dedup();
            }
        }
        ask
    }

    /// Ask `fetch` for every asset wanted sooner than it was asked for (or not asked for at all)
    /// that is not in, at the need it is wanted at, each once; it is asked for at that need from
    /// now on. Only what was wanted since the last ask is looked at.
    pub fn ask(&mut self, mut fetch: impl FnMut(&K, Need)) {
        for key in std::mem::take(&mut self.fresh) {
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.fresh = false;
                if entry.to_ask() {
                    fetch(&key, entry.need);
                    entry.asked = Some(entry.need);
                }
            }
        }
    }

    /// The most urgent asset (by need, then key) wanted, not in and never asked for, of those
    /// `take` takes: what a loader that works through its assets one at a time starts next. It
    /// is asked for at its need from then on ([`Residency::asked`]); one asked for once is not
    /// given again however much sooner it is wanted later.
    pub fn next(&mut self, take: impl Fn(&K) -> bool) -> Option<(K, Need)> {
        let (key, entry) = self
            .entries
            .iter_mut()
            .filter(|(key, entry)| entry.value.is_none() && entry.asked.is_none() && take(key))
            .min_by(|a, b| (a.1.need, a.0).cmp(&(b.1.need, b.0)))?;
        (entry.asked, entry.fresh) = (Some(entry.need), false);
        Some((key.clone(), entry.need))
    }

    /// Whether `key` was asked for (and is not let go since).
    pub fn asked<Q: Ord + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.entries.get(key).is_some_and(|e| e.asked.is_some())
    }

    /// The assets asked for and not in yet, the most urgent first (by need, then key), each with
    /// how soon it is wanted: what to look for among what has come (a loader that keeps what is
    /// wanted only `Later` in a cache until it is wanted sooner takes only those sooner).
    pub fn due(&self) -> Vec<(K, Need)> {
        let mut due: Vec<(K, Need)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.value.is_none() && e.asked.is_some())
            .map(|(key, e)| (key.clone(), e.need))
            .collect();
        due.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
        due
    }

    /// `key` has come: held as `value` while it is wanted. Whether it is (one nothing wants is
    /// not held).
    pub fn hold<Q: Ord + ?Sized>(&mut self, key: &Q, value: V) -> bool
    where
        K: Borrow<Q>,
    {
        match self.entries.get_mut(key) {
            Some(entry) => {
                entry.value = Some(value);
                true
            }
            None => false,
        }
    }

    /// Let `key` go: nothing wants it. What was held of it, if anything.
    pub fn release<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        self.entries.remove(key)?.value
    }

    /// Forget every asset held and everything asked for (what held them lost them): every asset
    /// still wanted is asked for again ([`Residency::ask`], [`Residency::next`]).
    pub fn forget(&mut self) {
        for entry in self.entries.values_mut() {
            (entry.value, entry.asked, entry.fresh) = (None, None, true);
        }
        self.fresh = self.entries.keys().cloned().collect();
    }

    /// Forget everything, wanted or not.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.fresh.clear();
    }

    /// What is held of `key`, if it is in.
    pub fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.entries.get(key)?.value.as_ref()
    }

    /// `key` as the book has it, and what is held of it, if it is in.
    pub fn get_key_value<Q: Ord + ?Sized>(&self, key: &Q) -> Option<(&K, &V)>
    where
        K: Borrow<Q>,
    {
        let (key, entry) = self.entries.get_key_value(key)?;
        Some((key, entry.value.as_ref()?))
    }

    /// Whether `key` is in.
    pub fn is_held<Q: Ord + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.get(key).is_some()
    }

    /// How soon `key` is wanted, if it is.
    pub fn need<Q: Ord + ?Sized>(&self, key: &Q) -> Option<Need>
    where
        K: Borrow<Q>,
    {
        Some(self.entries.get(key)?.need)
    }

    /// Every asset in, by key.
    pub fn held(&self) -> impl Iterator<Item = (&K, &V)> + '_ {
        self.entries.iter().filter_map(|(key, e)| Some((key, e.value.as_ref()?)))
    }

    /// Every asset wanted, by key: how soon, and what is held of it if it is in.
    pub fn iter(&self) -> impl Iterator<Item = (&K, Need, Option<&V>)> + '_ {
        self.entries.iter().map(|(key, e)| (key, e.need, e.value.as_ref()))
    }

    /// The assets wanted at `need` (exactly) and not in yet: what waits on them waits.
    pub fn waiting(&self, need: Need) -> impl Iterator<Item = &K> + '_ {
        self.entries.iter().filter(move |(_, e)| e.need == need && e.value.is_none()).map(|(key, _)| key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Asked for once at the need it is wanted, again only when wanted sooner, held once it has
    /// come, let go when nothing wants it, and asked for afresh once forgotten.
    #[test]
    fn an_asset_is_asked_for_once_at_its_need_held_and_let_go() {
        let mut r: Residency<&str, u32> = Residency::new();
        let mut asked = Vec::new();
        assert!(r.want("a", Need::Later));
        assert!(r.want("b", Need::Soon));
        r.ask(|k, need| asked.push((*k, need)));
        assert_eq!(asked, [("a", Need::Later), ("b", Need::Soon)]);
        assert!(!r.want("a", Need::Later), "asked at that need already");
        r.ask(|k, need| asked.push((*k, need)));
        assert_eq!(asked.len(), 2);
        assert!(r.want("a", Need::Now), "wanted sooner: asked again");
        r.ask(|k, need| asked.push((*k, need)));
        assert_eq!(asked[2], ("a", Need::Now));
        assert_eq!(r.due(), [("a", Need::Now), ("b", Need::Soon)], "the most urgent first");
        assert!(r.hold(&"a", 7) && r.is_held(&"a") && !r.hold(&"z", 1));
        assert!(!r.want("a", Need::Now), "in: never asked again");
        assert_eq!(r.due(), [("b", Need::Soon)]);
        assert_eq!(r.waiting(Need::Soon).collect::<Vec<_>>(), [&"b"]);
        assert_eq!(r.release(&"a"), Some(7));
        assert!(r.need(&"a").is_none() && r.get(&"a").is_none());
        r.hold(&"b", 2);
        r.forget();
        assert!(!r.is_held(&"b"));
        r.ask(|k, need| asked.push((*k, need)));
        assert_eq!(asked[3], ("b", Need::Soon), "forgotten: asked for again");
    }

    /// A loader working one at a time is given the most urgent never asked for, once.
    #[test]
    fn the_next_is_the_most_urgent_never_asked_for() {
        let mut r: Residency<u32> = Residency::new();
        r.want(3, Need::Soon);
        r.want(1, Need::Later);
        r.want(2, Need::Soon);
        assert_eq!(r.next(|&k| k != 2), Some((3, Need::Soon)));
        assert_eq!(r.next(|_| true), Some((2, Need::Soon)));
        r.want(3, Need::Now);
        assert_eq!(r.next(|_| true), Some((1, Need::Later)), "one asked for is not given again");
        assert_eq!(r.next(|_| true), None);
        assert!(r.asked(&3) && r.release(&3).is_none() && !r.asked(&3));
    }

    /// A loader that never asks and wants and lets go over and over keeps its book bounded.
    #[test]
    fn wanting_and_letting_go_over_and_over_stays_bounded() {
        let mut r: Residency<u32> = Residency::new();
        for round in 0..10_000u32 {
            r.want(round % 7, Need::Soon);
            r.next(|_| true);
            r.release(&(round % 7));
        }
        assert!(r.fresh.len() <= 2 * 7 + 64 + 1, "{}", r.fresh.len());
        r.want(1, Need::Later);
        let mut asked = Vec::new();
        r.ask(|k, need| asked.push((*k, need)));
        assert_eq!(asked, [(1, Need::Later)]);
    }
}
