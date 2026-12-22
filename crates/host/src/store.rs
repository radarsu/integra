//! Durable partitions: a world that outlives the process running it (a place players live in),
//! kept in a [`Backend`] between runs of the same schema, and across the nodes of a fleet.
//!
//! A partition is hosted under a **lease epoch** ([`Epoch`]): one higher every time it is given
//! to a node (hosted the first time, after a node is lost, moved). Everything a holder writes
//! goes under its epoch, so a node that lost its lease and does not know it yet writes where
//! nothing reads, and never removes what the newer holder needs:
//!
//! ```text
//! <name>/<epoch>/meta.json                 the commit marker, written last: format, game,
//!                                          schema, level, the tick of the snapshot it names
//! <name>/<epoch>/snapshots/<tick>.snap     the kernel snapshot at that tick (this build's
//!                                          schema)
//! <name>/<epoch>/content/<hash>.bin        the content nodes the snapshot names
//!                                          (`Game::content`), one each (`content_files`),
//!                                          read into the process's store before the world
//! <name>/<epoch>/journal/<first>-<last>.seg  every tick's input since the snapshot
//!                                          ([`crate::journal`])
//! ```
//!
//! Epochs and ticks are zero-padded so that keys list in order.
//!
//! **A save** ([`Stored::write`], on the writer thread) puts the content nodes the snapshot
//! names that are not under the epoch yet, the snapshot, then the meta naming it. Each put is
//! whole or nothing ([`Backend::put`]), so a save interrupted anywhere before the meta leaves
//! the previous meta in force, naming the previous snapshot, which is still there: only once the
//! meta is in place does retention remove the older snapshots of the epoch, the journal before
//! the new one, the content nodes it no longer names, and every older epoch whole.
//!
//! **A load** ([`Store::load`], as some epoch) reads the newest epoch at or before it that holds
//! a complete save (a meta), replays the journal after that snapshot (each tick checked against
//! its recorded hash), and runs [`Hosting::restored`]. A build that steps the world differently
//! from the one that journaled it (any change to the rules does, sooner or later) keeps the world
//! as of the last tick it replays to the recorded state, and drops the journal from there
//! ([`Loaded::diverged`]): what a crash under the old build would have lost, and no more. A newly given epoch's holder loads as it,
//! then [`Store::begin`]s: a snapshot under its own epoch, before it steps, so each epoch's
//! journal starts at a snapshot of its own and the older epochs can go.
//!
//! [`Stored::of`] takes everything a save needs from the partition (cheap: a byte copy and the
//! content nodes' Arcs) so that the simulation thread never encodes or writes.
//!
//! Loading never starts a world over: a store that cannot be read is [`StoreError::Unreadable`],
//! and what to do about it is the caller's (the server starts the whole game over).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::sync::Arc;

use integra_kernel::Epoch;
use integra_kernel::content::{self, ContentHash, Node};
use integra_kernel::{Game, Hosting, Partition, StateHash, TickInput};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backend::Backend;
use crate::content_files::{decode_node, encode_node};
use crate::journal::{JournalTick, decode_segment, segment_ticks};

/// The store's format: any change to the layout or to what a file holds. 2: epochs, snapshots
/// by tick, the journal; no document.
const FORMAT: u32 = 3;
const META: &str = "meta.json";
const SNAPSHOTS: &str = "snapshots/";
const CONTENT: &str = "content/";
const JOURNAL: &str = "journal/";

/// `meta.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoreMeta {
    pub format: u32,
    pub game: String,
    /// The schema fingerprint of the build that saved it, as 16 hex digits.
    pub schema: String,
    /// The git commit of the build that saved it (`-dirty` with uncommitted changes), `None`
    /// when unknown.
    #[serde(default)]
    pub commit: Option<String>,
    /// The level the partition was created from, if any.
    pub level: Option<String>,
    /// The epoch it was saved under.
    pub epoch: u64,
    /// The tick of the snapshot this meta names.
    pub tick: u64,
    /// Unix seconds.
    pub saved: u64,
}

#[derive(Debug)]
pub enum StoreError {
    Io(io::Error),
    /// The files are there but cannot be read as this game's world.
    Unreadable(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Io(e) => write!(f, "{e}"),
            StoreError::Unreadable(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> Self {
        StoreError::Io(e)
    }
}

/// A partition loaded from a store.
pub struct Loaded<G: Game> {
    pub partition: Partition<G>,
    /// What [`Hosting::restored`] reported.
    pub restored: Value,
    pub meta: StoreMeta,
    /// The epoch it was read from (the newest complete one at or before the store's).
    pub epoch: Epoch,
    /// How many journaled ticks were replayed onto the snapshot.
    pub replayed: u64,
    /// Where this build stopped replaying the journal, if it did before its end: the world is
    /// as of the tick before, and the journal from there is dropped.
    pub diverged: Option<Diverged>,
}

/// A journaled tick this build does not step to the state the journal recorded after it: a
/// build that steps the world differently from the one that wrote the journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Diverged {
    /// The tick (of its input) it differs at: the first one dropped.
    pub tick: u64,
    pub recorded: StateHash,
    pub replayed: StateHash,
    /// How many journaled ticks were dropped, that one included.
    pub dropped: u64,
}

impl fmt::Display for Diverged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Diverged { tick, recorded, replayed, dropped } = self;
        write!(
            f,
            "this build steps the world differently from the one that journaled it: at tick {tick} the journal \
             recorded state {recorded}, this build reached {replayed}; kept as of tick {tick}, {dropped} journaled \
             ticks dropped"
        )
    }
}

/// One partition in a backend, as held under one epoch: what this epoch's holder reads and
/// writes. Cheap to clone (the writer thread gets one per save).
#[derive(Clone)]
pub struct Store {
    backend: Arc<dyn Backend>,
    name: String,
    epoch: Epoch,
}

impl fmt::Display for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{} (epoch {})", self.backend.location(), self.name, self.epoch.0)
    }
}

impl fmt::Debug for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Store({self})")
    }
}

/// `<name>/<epoch>/`.
fn epoch_prefix(name: &str, epoch: Epoch) -> String {
    format!("{name}/{:020}/", epoch.0)
}

fn snapshot_key(epoch_prefix: &str, tick: u64) -> String {
    format!("{epoch_prefix}{SNAPSHOTS}{tick:020}.snap")
}

fn node_key(epoch_prefix: &str, hash: ContentHash) -> String {
    format!("{epoch_prefix}{CONTENT}{}.bin", hash.hex())
}

/// What a key under `<name>/` is of: its epoch and the rest (`meta.json`, `content/<hash>.bin`).
fn split_key<'a>(key: &'a str, name: &str) -> Option<(Epoch, &'a str)> {
    let rest = key.strip_prefix(name)?.strip_prefix('/')?;
    let (epoch, rest) = rest.split_once('/')?;
    Some((Epoch(epoch.parse().ok()?), rest))
}

impl Store {
    /// `name`'s partition in `backend`, held under `epoch`.
    pub fn new(backend: Arc<dyn Backend>, name: &str, epoch: Epoch) -> Store {
        Store { backend, name: name.to_string(), epoch }
    }

    pub fn backend(&self) -> &Arc<dyn Backend> {
        &self.backend
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn epoch(&self) -> Epoch {
        self.epoch
    }

    pub(crate) fn epoch_prefix(&self) -> String {
        epoch_prefix(&self.name, self.epoch)
    }

    /// Every key of this partition, any epoch, by epoch.
    fn keys_by_epoch(&self) -> io::Result<BTreeMap<Epoch, Vec<String>>> {
        let mut by_epoch: BTreeMap<Epoch, Vec<String>> = BTreeMap::new();
        for key in self.backend.list(&format!("{}/", self.name))? {
            if let Some((epoch, _)) = split_key(&key, &self.name) {
                by_epoch.entry(epoch).or_default().push(key);
            }
        }
        Ok(by_epoch)
    }

    /// Whether anything was ever written here, under any epoch (a name in use).
    pub fn exists(&self) -> io::Result<bool> {
        Ok(!self.keys_by_epoch()?.is_empty())
    }

    /// The newest epoch at or before this store's that holds a complete save, with its meta;
    /// `None` if there is none. A meta this build cannot read is an error.
    pub fn newest(&self) -> Result<Option<(Epoch, StoreMeta)>, StoreError> {
        let complete = self
            .keys_by_epoch()?
            .into_iter()
            .filter(|(epoch, keys)| *epoch <= self.epoch && keys.iter().any(|k| k.ends_with(&format!("/{META}"))))
            .map(|(epoch, _)| epoch)
            .next_back();
        let Some(epoch) = complete else { return Ok(None) };
        let key = format!("{}{META}", epoch_prefix(&self.name, epoch));
        let bytes = self
            .backend
            .get(&key)?
            .ok_or_else(|| StoreError::Unreadable(format!("{self}: {key} vanished while it was read")))?;
        let meta: StoreMeta =
            serde_json::from_slice(&bytes).map_err(|e| StoreError::Unreadable(format!("{self}: {key}: {e}")))?;
        if meta.format != FORMAT {
            return Err(StoreError::Unreadable(format!(
                "{self}: store format {}, this build reads {FORMAT}",
                meta.format
            )));
        }
        Ok(Some((epoch, meta)))
    }

    /// Load the newest complete save at or before this epoch: its snapshot, the journal after it
    /// replayed with each replayed tick handed to `on_tick` (the partition after it, and its
    /// input: for whatever the rules earned in those ticks), then [`Hosting::restored`]. `None`
    /// if nothing is stored. An incompatible or unreadable store is an error. A journal this
    /// build does not replay to the states it recorded is replayed up to the first tick it
    /// differs at, and the rest dropped ([`Loaded::diverged`]).
    pub fn load<G: Hosting>(
        &self,
        level: Option<&str>,
        mut on_tick: impl FnMut(&Partition<G>, &TickInput<G::Command>),
    ) -> Result<Option<Loaded<G>>, StoreError> {
        let Some((epoch, meta)) = self.newest()? else { return Ok(None) };
        let open_with =
            || crate::open_with(meta.commit.as_deref(), &format!("inspect {}/{}", self.backend.location(), self.name));
        if meta.game != G::NAME {
            return Err(StoreError::Unreadable(format!(
                "{self} holds a world of `{}`, not `{}`; {}",
                meta.game,
                G::NAME,
                open_with()
            )));
        }
        let prefix = epoch_prefix(&self.name, epoch);
        let keys = self.backend.list(&prefix)?;
        // What the world names, before its snapshot is read.
        self.load_content(&prefix, &keys).map_err(|e| StoreError::Unreadable(format!("{self}: content: {e}")))?;
        let snapshot = snapshot_key(&prefix, meta.tick);
        let bytes = self.backend.get(&snapshot)?.ok_or_else(|| {
            StoreError::Unreadable(format!("{self}: {META} names tick {}, but {snapshot} is not there", meta.tick))
        })?;
        let mut partition = Partition::<G>::from_snapshot(&bytes)
            .map_err(|e| StoreError::Unreadable(format!("{self}: {snapshot}: {e}; {}", open_with())))?;
        if partition.tick() != meta.tick {
            return Err(StoreError::Unreadable(format!(
                "{self}: {snapshot} is at tick {}, not {} as its name says",
                partition.tick(),
                meta.tick
            )));
        }
        let journal = self.journal_after(&prefix, &keys, meta.tick)?;
        let mut diverged = None;
        let mut replayed = 0;
        for tick in &journal {
            let input = tick.input::<G>().map_err(|e| StoreError::Unreadable(format!("{self}: journal: {e}")))?;
            partition.step(&input);
            let reached = partition.hash();
            if reached != tick.hash() {
                let dropped = journal.len() as u64 - replayed;
                diverged = Some(Diverged { tick: tick.tick(), recorded: tick.hash(), replayed: reached, dropped });
                break;
            }
            on_tick(&partition, &input);
            replayed += 1;
        }
        if diverged.is_some() {
            // It stepped the tick it differs at: the world as of the tick before is the snapshot
            // and the ticks that matched, stepped again.
            partition = Partition::<G>::from_snapshot(&bytes)
                .map_err(|e| StoreError::Unreadable(format!("{self}: {snapshot}: {e}")))?;
            for tick in &journal[..replayed as usize] {
                let input = tick.input::<G>().map_err(|e| StoreError::Unreadable(format!("{self}: journal: {e}")))?;
                partition.step(&input);
            }
        }
        let restored = G::restored(partition.world_mut(), level)
            .map_err(|e| StoreError::Unreadable(format!("{self}: this build cannot take the world on: {e}")))?;
        Ok(Some(Loaded { partition, restored, meta, epoch, replayed, diverged }))
    }

    /// Keep every content node under `prefix` (its keys among `keys`) in this process's
    /// content store. A node that does not read, or whose bytes are not what its name says,
    /// is an error.
    fn load_content(&self, prefix: &str, keys: &[String]) -> Result<(), String> {
        for key in keys {
            let Some(hash) = key
                .strip_prefix(prefix)
                .and_then(|k| k.strip_prefix(CONTENT))
                .and_then(|k| k.strip_suffix(".bin"))
                .and_then(ContentHash::from_hex)
            else {
                continue;
            };
            if content::contains(hash) {
                continue;
            }
            let bytes =
                self.backend.get(key).map_err(|e| format!("{key}: {e}"))?.ok_or_else(|| format!("{key} vanished"))?;
            let (children, bytes) = decode_node(&bytes).map_err(|e| format!("{key}: {e}"))?;
            content::receive(hash, &children, bytes).map_err(|e| format!("{key}: {e}"))?;
        }
        Ok(())
    }

    /// Every journaled tick under `prefix` (its keys among `keys`) from tick `from` on, in order.
    /// A segment that does not read as one, or a gap between segments, is an error.
    fn journal_after(&self, prefix: &str, keys: &[String], from: u64) -> Result<Vec<JournalTick>, StoreError> {
        let mut segments: Vec<((u64, u64), &String)> = keys
            .iter()
            .filter_map(|key| {
                let name = key.strip_prefix(prefix)?.strip_prefix(JOURNAL)?;
                Some((segment_ticks(name)?, key))
            })
            .collect();
        segments.sort_unstable();
        let mut journal: Vec<JournalTick> = Vec::new();
        for (range, key) in segments {
            if range.1 < from || (integra_kernel::fault!("host.load_skips_segment_at_snapshot") && range.1 == from) {
                continue; // before the snapshot: covered by it
            }
            let bytes =
                self.backend.get(key)?.ok_or_else(|| StoreError::Unreadable(format!("{self}: {key} vanished")))?;
            let ticks =
                decode_segment(&bytes, range).map_err(|e| StoreError::Unreadable(format!("{self}: {key}: {e}")))?;
            for tick in ticks {
                if tick.tick() < from {
                    continue;
                }
                let next = journal.last().map_or(from, |t| t.tick() + 1);
                if tick.tick() != next {
                    return Err(StoreError::Unreadable(format!(
                        "{self}: the journal has a gap: {key} continues at tick {}, the world is at {next}",
                        tick.tick()
                    )));
                }
                journal.push(tick);
            }
        }
        Ok(journal)
    }

    /// The first save under this epoch: the snapshot its journal starts from. The holder of a
    /// newly given epoch calls it with the partition as loaded, before stepping it. An epoch
    /// something was already written under is refused: an epoch is given once.
    pub fn begin(&self, stored: &Stored) -> io::Result<()> {
        if !self.backend.list(&self.epoch_prefix())?.is_empty() && !integra_kernel::fault!("host.epoch_begun_twice") {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{self}: this epoch already holds a save; an epoch is given to one holder once"),
            ));
        }
        stored.write(self)
    }

    /// Remove everything of this partition, every epoch: a reset.
    pub fn erase(&self) -> io::Result<()> {
        for key in self.backend.list(&format!("{}/", self.name))? {
            self.backend.delete(&key)?;
        }
        Ok(())
    }
}

/// A partition's state taken for saving ([`Stored::of`]), written by [`Stored::write`]: only
/// its snapshot (a byte copy) and the content nodes' Arcs are taken on the simulation thread;
/// encoding and writing happen where it is written.
pub struct Stored {
    snapshot: Vec<u8>,
    /// Every content node the world names (their Arcs, taken with the snapshot).
    content: Vec<(ContentHash, Node)>,
    meta: StoreMeta,
}

impl Stored {
    /// Everything a save needs from `partition`, taken now, to be written under `epoch`.
    pub fn of<G: Game>(partition: &Partition<G>, level: Option<&str>, epoch: Epoch) -> Stored {
        let world = partition.world();
        Stored {
            snapshot: partition.snapshot().into_bytes(),
            content: crate::content_of(partition),
            meta: StoreMeta {
                format: FORMAT,
                game: G::NAME.to_string(),
                schema: format!("{:016x}", world.schema().fingerprint()),
                commit: crate::commit().map(String::from),
                level: level.map(String::from),
                epoch: epoch.0,
                tick: world.tick(),
                saved: integra_protocol::unix_now(),
            },
        }
    }

    pub fn tick(&self) -> u64 {
        self.meta.tick
    }

    /// Write it under `store`'s epoch: the content nodes it names that are not there yet (side
    /// by side where the backend can), the snapshot, then the meta naming it, which commits the
    /// save; and once that is in place, remove what it supersedes: the epoch's older snapshots,
    /// its journal before this snapshot, the content nodes no longer named, and every older
    /// epoch.
    pub fn write(&self, store: &Store) -> io::Result<()> {
        let prefix = store.epoch_prefix();
        let before = store.keys_by_epoch()?;
        let present: BTreeSet<&String> = before.get(&store.epoch).into_iter().flatten().collect();
        let nodes: Vec<(String, Vec<u8>)> = self
            .content
            .iter()
            .map(|(hash, node)| (node_key(&prefix, *hash), node))
            .filter(|(key, _)| !present.contains(key))
            .map(|(key, node)| (key, encode_node(node)))
            .collect();
        store.backend.put_all(&nodes)?;
        store.backend.put(&snapshot_key(&prefix, self.meta.tick), &self.snapshot)?;
        store
            .backend
            .put(&format!("{prefix}{META}"), &serde_json::to_vec_pretty(&self.meta).map_err(io::Error::other)?)?;
        self.retain(store, before)
    }

    /// Remove what this save, in place, supersedes among `keys` (the partition's keys as they
    /// were before it).
    fn retain(&self, store: &Store, keys: BTreeMap<Epoch, Vec<String>>) -> io::Result<()> {
        let prefix = store.epoch_prefix();
        let named: BTreeSet<String> = self.content.iter().map(|(hash, _)| node_key(&prefix, *hash)).collect();
        let snapshot = snapshot_key(&prefix, self.meta.tick);
        for (epoch, keys) in keys {
            if epoch > store.epoch && !integra_kernel::fault!("host.stale_holder_deletes_newer_epoch") {
                continue; // a newer holder's: never ours to touch
            }
            for key in keys {
                let stale = if epoch < store.epoch {
                    true
                } else {
                    let rest = &key[prefix.len()..];
                    if let Some(name) = rest.strip_prefix(JOURNAL) {
                        segment_ticks(name).is_some_and(|(_, last)| last < self.meta.tick)
                    } else if rest.starts_with(SNAPSHOTS) {
                        key != snapshot
                    } else if rest.starts_with(CONTENT) {
                        !named.contains(&key)
                    } else {
                        false
                    }
                };
                if stale {
                    store.backend.delete(&key)?;
                }
            }
        }
        Ok(())
    }
}
