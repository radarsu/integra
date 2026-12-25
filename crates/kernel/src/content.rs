//! Content-addressed state: immutable byte nodes a world refers to by hash.
//!
//! Some state is large and changes a little at a time (a destructible volume of thousands of
//! voxel bricks). Kept in components, every snapshot, fork, hash and keyframe would carry all of
//! it, every tick. Kept here instead, a world holds only the [`ContentHash`]es of the nodes it
//! means (a few small rows), and the bytes live once per process, shared by every world, fork and
//! snapshot that names them.
//!
//! **Still all in the world.** A node is immutable and named by the hash of its bytes (and of the
//! nodes it names, its *children*), so a world's hash, which covers the hashes it holds, covers
//! the content too, and a world restored from a snapshot means exactly what the original did as
//! long as the nodes it names are here. That is the drivers' part (see [`Game::content`]): a
//! server sends a client every node a state names before the state, a recording and a stored
//! world write the nodes beside their snapshots. Like the terrain's memo, the store is not state:
//! a process holds the same bytes under a hash whichever way they reached it.
//!
//! **Kept while named.** Nodes no world names any more are dropped by [`collect`], which drivers
//! call now and then with the roots their worlds name; a node unnamed by every caller for
//! [`RETAIN_EPOCHS`] collections goes, so several drivers in one process (tests that host a
//! server and its clients) never drop each other's.
//!
//! [`Game::content`]: crate::Game::content

use std::any::Any;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::{Xxh3, xxh3_128};

/// The name of a content node: a 128-bit hash of its children and bytes. All zeros is no node.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct ContentHash(pub [u64; 2]);

impl ContentHash {
    pub const NONE: ContentHash = ContentHash([0, 0]);

    pub fn is_none(&self) -> bool {
        *self == Self::NONE
    }

    /// The hash as 32 hex digits (a file name).
    pub fn hex(&self) -> String {
        format!("{:016x}{:016x}", self.0[0], self.0[1])
    }

    /// The hash a [`ContentHash::hex`] string names.
    pub fn from_hex(text: &str) -> Option<ContentHash> {
        if text.len() != 32 || !text.is_ascii() {
            return None;
        }
        let a = u64::from_str_radix(&text[..16], 16).ok()?;
        let b = u64::from_str_radix(&text[16..], 16).ok()?;
        Some(ContentHash([a, b]))
    }
}

impl fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", &self.hex()[..12])
    }
}

/// The hash a node of `children` and `bytes` is named by: XXH3-128 of how many children and bytes
/// it has, its children's hashes, then its bytes. Deterministic on every target. Not
/// cryptographic: content is what the rules made, not what anyone chose.
pub fn hash_of(children: &[ContentHash], bytes: &[u8]) -> ContentHash {
    let counts = [children.len() as u64, bytes.len() as u64];
    let parts: [&[u8]; 3] = [bytemuck::bytes_of(&counts), bytemuck::cast_slice(children), bytes];
    let len: usize = parts.iter().map(|part| part.len()).sum();
    let mut whole = [0; WHOLE];
    let digest = if len <= WHOLE {
        // Most nodes are small, and the hasher costs more to set up than their bytes to gather.
        let mut at = 0;
        for part in parts {
            whole[at..at + part.len()].copy_from_slice(part);
            at += part.len();
        }
        xxh3_128(&whole[..len])
    } else {
        let mut h = Xxh3::new();
        parts.iter().for_each(|part| h.update(part));
        h.digest128()
    };
    let out = ContentHash([digest as u64, (digest >> 64) as u64]);
    if out.is_none() { ContentHash([1, 0]) } else { out }
}

/// The most bytes hashed all at once.
const WHOLE: usize = 512;

/// How many [`collect`]s a node no caller names survives.
pub const RETAIN_EPOCHS: u64 = 240;

/// One node: its bytes, the nodes it names, and what it decodes to (kept with it).
#[derive(Clone)]
pub struct Node {
    pub bytes: Arc<[u8]>,
    pub children: Arc<[ContentHash]>,
}

struct Entry {
    node: Node,
    decoded: Option<Arc<dyn Any + Send + Sync>>,
    /// The epoch it was last made, received or named in.
    seen: u64,
}

/// Finds a node by its name, which is a hash already: the first half of it is as good as any made of it.
#[derive(Default)]
struct ByName(u64);

impl Hasher for ByName {
    fn write(&mut self, name: &[u8]) {
        self.0 = u64::from_le_bytes(name[..8].try_into().expect("a content hash"));
    }
    fn write_usize(&mut self, _len: usize) {}
    fn finish(&self) -> u64 {
        self.0
    }
}

#[derive(Default)]
struct Store {
    nodes: HashMap<ContentHash, Entry, BuildHasherDefault<ByName>>,
    epoch: u64,
    bytes: usize,
    /// The last collection, while nothing has been made, received or touched since.
    last: Option<Collected>,
}

/// What a collection found ([`collect`]): its roots (sorted, without repeats), the epoch it named
/// what they reach in (every node `seen` in it is one of those), and the epoch the longest unnamed
/// of the other nodes was last seen in (`u64::MAX`: none).
///
/// While nothing is made, received or touched, the same roots reach the same nodes, so a
/// collection with them again would name those again and drop only what has gone unnamed too
/// long: until something has, it just counts the epoch, and leaves the nodes it would name `seen`
/// where the last one left them. [`Store::settle`] brings them up to date before anything reads
/// or changes when nodes were seen: the store is then exactly what naming them every time leaves.
struct Collected {
    roots: Vec<ContentHash>,
    named: u64,
    oldest: u64,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(|| Mutex::new(Store::default()));

fn store() -> MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Keep a node made here; its name. Its children must already be kept.
pub fn put(children: &[ContentHash], bytes: impl AsRef<[u8]> + Into<Arc<[u8]>>) -> ContentHash {
    let hash = hash_of(children, bytes.as_ref());
    // Made again, most of the time: it is only named.
    if !touch(hash) {
        insert(hash, Node { bytes: bytes.into(), children: children.into() });
    }
    hash
}

/// Keep a node that arrived from elsewhere (a server, a file) under the name it came with,
/// refusing it if that is not its hash.
pub fn receive(hash: ContentHash, children: &[ContentHash], bytes: impl Into<Arc<[u8]>>) -> Result<(), String> {
    let bytes = bytes.into();
    let actual = hash_of(children, &bytes);
    if actual != hash {
        return Err(format!("content {hash:?} arrived with the bytes of {actual:?}"));
    }
    insert(hash, Node { bytes, children: children.into() });
    Ok(())
}

fn insert(hash: ContentHash, node: Node) {
    store().insert(hash, node);
}

/// Name a kept node again (and everything it names): it is kept as long as if it were new.
/// Whether it is kept.
pub fn touch(hash: ContentHash) -> bool {
    store().touch(hash)
}

impl Store {
    fn insert(&mut self, hash: ContentHash, node: Node) {
        self.settle();
        if self.nodes.contains_key(&hash) {
            // Made again: it, and everything it names, is as fresh as if it were new.
            self.mark(hash);
            return;
        }
        self.bytes += node.bytes.len() + node.children.len() * size_of::<ContentHash>();
        self.nodes.insert(hash, Entry { node, decoded: None, seen: self.epoch });
    }

    fn touch(&mut self, hash: ContentHash) -> bool {
        self.settle();
        if !self.nodes.contains_key(&hash) {
            return false;
        }
        self.mark(hash);
        true
    }

    /// Name `hash` and everything under it in this epoch.
    fn mark(&mut self, hash: ContentHash) {
        let epoch = self.epoch;
        let mut stack = vec![hash];
        while let Some(h) = stack.pop() {
            if let Some(entry) = self.nodes.get_mut(&h)
                && entry.seen != epoch
            {
                entry.seen = epoch;
                stack.extend(entry.node.children.iter().copied());
            }
        }
    }

    /// Name in this epoch what the last collection named, if collections since found the same
    /// roots and left it as it was ([`Collected`]), and forget that collection: the store is
    /// about to change.
    fn settle(&mut self) {
        if let Some(last) = self.last.take()
            && last.named != self.epoch
        {
            for entry in self.nodes.values_mut() {
                if entry.seen == last.named {
                    entry.seen = self.epoch;
                }
            }
        }
    }

    fn collect(&mut self, roots: &[ContentHash]) -> usize {
        let mut roots = roots.to_vec();
        roots.sort_unstable();
        roots.dedup();
        if let Some(last) = &self.last
            && last.roots == roots
            && last.oldest.saturating_add(RETAIN_EPOCHS) > self.epoch
        {
            // The same nodes named again, and none of the others old enough to go.
            self.epoch += 1;
            return 0;
        }
        self.settle();
        self.epoch += 1;
        let epoch = self.epoch;
        for &root in &roots {
            self.mark(root);
        }
        let mut stale = Vec::new();
        let mut oldest = u64::MAX;
        for (&hash, entry) in &self.nodes {
            if entry.seen + RETAIN_EPOCHS < epoch {
                stale.push(hash);
            } else if entry.seen != epoch {
                oldest = oldest.min(entry.seen);
            }
        }
        for h in &stale {
            if let Some(e) = self.nodes.remove(h) {
                self.bytes -= e.node.bytes.len() + e.node.children.len() * size_of::<ContentHash>();
            }
        }
        self.last = Some(Collected { roots, named: epoch, oldest });
        stale.len()
    }
}

/// The node named `hash`, if it is kept.
pub fn get(hash: ContentHash) -> Option<Node> {
    store().nodes.get(&hash).map(|e| e.node.clone())
}

/// Whether the node named `hash` is kept.
pub fn contains(hash: ContentHash) -> bool {
    store().nodes.contains_key(&hash)
}

/// What node `hash` decodes to, decoding it with `decode` the first time it is asked (which must
/// be a pure function of the node and the nodes it names). `None` if the node is not kept, if
/// `decode` gives up (a child it reads is not here yet: nothing is kept, so a later ask decodes
/// again), or if it was decoded to another type.
pub fn decoded<T: Any + Send + Sync>(hash: ContentHash, decode: impl FnOnce(&Node) -> Option<T>) -> Option<Arc<T>> {
    let node = {
        let store = store();
        let entry = store.nodes.get(&hash)?;
        if let Some(d) = &entry.decoded {
            return d.clone().downcast::<T>().ok();
        }
        entry.node.clone()
    };
    // Decoding may read other nodes (a page reads its bricks): outside the lock.
    let value: Arc<T> = Arc::new(decode(&node)?);
    let mut store = store();
    if let Some(entry) = store.nodes.get_mut(&hash) {
        if let Some(d) = &entry.decoded
            && let Ok(t) = d.clone().downcast::<T>()
        {
            return Some(t);
        }
        entry.decoded = Some(value.clone());
    }
    Some(value)
}

/// Every node reachable from `roots` that `known` does not already have, children before the
/// nodes naming them (the order to send them in). A known node is taken to have its children
/// known too. Nodes not kept here are skipped.
pub fn missing(roots: &[ContentHash], mut known: impl FnMut(ContentHash) -> bool) -> Vec<(ContentHash, Node)> {
    let store = store();
    let mut out = Vec::new();
    let mut visited = BTreeSet::new();
    for &root in roots {
        walk(&store, root, &mut known, &mut visited, &mut out);
    }
    out
}

fn walk(
    store: &Store,
    hash: ContentHash,
    known: &mut impl FnMut(ContentHash) -> bool,
    visited: &mut BTreeSet<ContentHash>,
    out: &mut Vec<(ContentHash, Node)>,
) {
    if hash.is_none() || !visited.insert(hash) || known(hash) {
        return;
    }
    let Some(entry) = store.nodes.get(&hash) else { return };
    for &child in entry.node.children.iter() {
        walk(store, child, known, visited, out);
    }
    out.push((hash, entry.node.clone()));
}

/// Whether this process holds `root` and every node under it: what a client may tell a server it
/// need not send again.
pub fn held_whole(root: ContentHash) -> bool {
    fn whole(store: &Store, hash: ContentHash, seen: &mut BTreeSet<ContentHash>) -> bool {
        if hash.is_none() || !seen.insert(hash) {
            return true;
        }
        let Some(entry) = store.nodes.get(&hash) else { return false };
        entry.node.children.iter().all(|&child| whole(store, child, seen))
    }
    !root.is_none() && whole(&store(), root, &mut BTreeSet::new())
}

/// Every node reachable from `roots` (each once, children first), whether known elsewhere or not.
pub fn reachable(roots: &[ContentHash]) -> Vec<(ContentHash, Node)> {
    missing(roots, |_| false)
}

/// A collection: everything reachable from `roots` (in any order, repeats allowed) is named now;
/// nodes nobody has named (or made) for [`RETAIN_EPOCHS`] collections are dropped. Returns how
/// many were. One that names what the last did, nothing having been made, received or touched
/// since, and has nothing old enough to drop, only counts (`Collected`): what it leaves is the
/// same.
pub fn collect(roots: &[ContentHash]) -> usize {
    store().collect(roots)
}

/// How many nodes are kept, and how many bytes they hold.
pub fn usage() -> (usize, usize) {
    let store = store();
    (store.nodes.len(), store.bytes)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::Random;

    /// The one definition of a node's name, whichever way its bytes are hashed.
    #[test]
    fn a_name_is_the_hash_of_the_counts_the_children_and_the_bytes() {
        let mut rng = Random::seeded(8);
        for (children, bytes) in [(0, 0), (0, 1), (3, 40), (0, 496), (0, 497), (31, 0), (32, 0), (1, 480), (1, 481), (40, 9000)] {
            let children: Vec<ContentHash> = (0..children).map(|_| ContentHash([rng.next_u64(), rng.next_u64()])).collect();
            let bytes: Vec<u8> = (0..bytes).map(|_| rng.next_u64() as u8).collect();
            let mut whole = Vec::new();
            whole.extend((children.len() as u64).to_le_bytes());
            whole.extend((bytes.len() as u64).to_le_bytes());
            whole.extend(children.iter().flat_map(|c| c.0).flat_map(u64::to_le_bytes));
            whole.extend(&bytes);
            let digest = xxh3_128(&whole);
            assert_eq!(hash_of(&children, &bytes), ContentHash([digest as u64, (digest >> 64) as u64]));
        }
    }

    /// When `store` last saw each node it keeps, as naming every root at every collection would
    /// have left it (what the last collection named is seen now, if later ones only counted).
    fn seen(store: &Store) -> BTreeMap<ContentHash, u64> {
        let named = store.last.as_ref().map(|last| last.named);
        store.nodes.iter().map(|(&h, e)| (h, if Some(e.seen) == named { store.epoch } else { e.seen })).collect()
    }

    /// A collection that only counts leaves the store exactly as one that names everything again:
    /// the same nodes kept and dropped, each seen when it would have been, through nodes made,
    /// made again, touched and left unnamed, and roots that stay the same for long stretches.
    #[test]
    fn a_collection_that_only_counts_leaves_what_a_full_one_does() {
        let mut rng = Random::seeded(3);
        let (mut quick, mut full) = (Store::default(), Store::default());
        let mut made: Vec<ContentHash> = Vec::new();
        let mut roots: Vec<ContentHash> = Vec::new();
        let (mut counted, mut dropped) = (0, 0);
        for step in 0..6000 {
            match rng.below(100) {
                0..=2 => {
                    let children: Vec<ContentHash> = (0..if made.is_empty() { 0 } else { rng.below(3) })
                        .map(|_| made[rng.below(made.len() as u32) as usize])
                        .filter(|h| quick.nodes.contains_key(h))
                        .collect();
                    let bytes: Arc<[u8]> = rng.next_u64().to_le_bytes().into();
                    let hash = hash_of(&children, &bytes);
                    let node = Node { bytes, children: children.into() };
                    quick.insert(hash, node.clone());
                    full.insert(hash, node);
                    made.push(hash);
                }
                3 if !made.is_empty() => {
                    let hash = made[rng.below(made.len() as u32) as usize];
                    if let Some(node) = quick.nodes.get(&hash).map(|e| e.node.clone()) {
                        quick.insert(hash, node.clone());
                        full.insert(hash, node);
                    }
                }
                4 if !made.is_empty() => {
                    let hash = made[rng.below(made.len() as u32) as usize];
                    assert_eq!(quick.touch(hash), full.touch(hash));
                }
                5 | 6 if !made.is_empty() => {
                    // Other roots, now and then (in another order, with repeats: the same set).
                    roots = (0..rng.below(4)).map(|_| made[rng.below(made.len() as u32) as usize]).collect();
                }
                7 => roots.reverse(),
                8 if !roots.is_empty() => roots.push(roots[0]),
                _ => {
                    full.last = None;
                    let gone = full.collect(&roots);
                    assert_eq!(quick.collect(&roots), gone, "step {step}: dropped");
                    dropped += gone;
                    counted += usize::from(quick.last.as_ref().is_some_and(|last| last.named != quick.epoch));
                }
            }
            assert_eq!(quick.epoch, full.epoch);
            assert_eq!(quick.bytes, full.bytes, "step {step}");
            assert_eq!(seen(&quick), seen(&full), "step {step}");
        }
        assert!(counted > 1000 && dropped > 10, "both kinds of collection ran: {counted} counted, {dropped} dropped");
    }
}
