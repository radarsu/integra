//! The hosted partitions, by key.
//!
//! Every partition this server hosts has a [`Key`] for as long as it is hosted: given when it is
//! hosted, one higher than the last (never reused while the process runs), so a partition let go
//! ([`Server::let_go`](super::Server)) never leaves anything that named it pointing at another.
//! Everything that refers to a hosted partition (a session's place, a live screening, an actor
//! waiting for a level being built, an episode going on) holds its key, never its position.
//!
//! The partitions are kept in key order, which is *hosted order*: the order messages are
//! delivered in, departures carried out and partitions told the time.

use super::*;

/// A hosted partition's key (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(pub u64);

impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// The hosted partitions, in key (hosted) order.
pub(crate) struct Hosts<G: Game> {
    list: Vec<Hosted<G>>,
    next: u64,
}

impl<G: Game> Hosts<G> {
    pub(crate) fn new() -> Self {
        Hosts { list: Vec::new(), next: 0 }
    }

    /// Host `hosted`, last in hosted order, under a new key.
    pub(crate) fn push(&mut self, mut hosted: Hosted<G>) -> Key {
        let key = Key(self.next);
        self.next += 1;
        hosted.key = key;
        self.list.push(hosted);
        key
    }

    /// Let partition `key` go, and hand it back.
    pub(crate) fn remove(&mut self, key: Key) -> Hosted<G> {
        let at = self.position(key).unwrap_or_else(|| panic!("no partition {key} is hosted"));
        self.list.remove(at)
    }

    /// Where partition `key` is in hosted order (what slices taken in that order index by).
    pub(crate) fn position(&self, key: Key) -> Option<usize> {
        self.list.binary_search_by_key(&key, |h| h.key).ok()
    }

    pub(crate) fn get(&self, key: Key) -> Option<&Hosted<G>> {
        self.position(key).map(|at| &self.list[at])
    }

    pub(crate) fn get_mut(&mut self, key: Key) -> Option<&mut Hosted<G>> {
        self.position(key).map(|at| &mut self.list[at])
    }

    /// The partition hosted under `name`.
    pub(crate) fn by_name(&self, name: &str) -> Option<Key> {
        self.list.iter().find(|h| h.name == name).map(|h| h.key)
    }

    pub(crate) fn keys(&self) -> Vec<Key> {
        self.list.iter().map(|h| h.key).collect()
    }

    pub(crate) fn first(&self) -> Option<&Hosted<G>> {
        self.list.first()
    }

    pub(crate) fn len(&self) -> usize {
        self.list.len()
    }

    pub(crate) fn iter(&self) -> std::slice::Iter<'_, Hosted<G>> {
        self.list.iter()
    }
}

impl<G: Game> std::ops::Index<Key> for Hosts<G> {
    type Output = Hosted<G>;

    fn index(&self, key: Key) -> &Hosted<G> {
        self.get(key).unwrap_or_else(|| panic!("no partition {key} is hosted"))
    }
}

impl<G: Game> std::ops::IndexMut<Key> for Hosts<G> {
    fn index_mut(&mut self, key: Key) -> &mut Hosted<G> {
        let at = self.position(key).unwrap_or_else(|| panic!("no partition {key} is hosted"));
        &mut self.list[at]
    }
}

impl<'a, G: Game> IntoIterator for &'a Hosts<G> {
    type Item = &'a Hosted<G>;
    type IntoIter = std::slice::Iter<'a, Hosted<G>>;

    fn into_iter(self) -> Self::IntoIter {
        self.list.iter()
    }
}

impl<'a, G: Game> IntoIterator for &'a mut Hosts<G> {
    type Item = &'a mut Hosted<G>;
    type IntoIter = std::slice::IterMut<'a, Hosted<G>>;

    fn into_iter(self) -> Self::IntoIter {
        self.list.iter_mut()
    }
}
