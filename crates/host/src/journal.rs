//! The journal: every tick's input, kept beside a stored world so that a crash loses almost
//! nothing. A partition is deterministic, so its world at any tick is the last snapshot plus
//! the [`TickInput`]s since; the [`Store`] writes the snapshot every so often, and the journal
//! writes the inputs in between, about every [`JOURNAL_FLUSH`], as **segments** under the
//! holder's epoch (the layout: [`crate::store`]). [`Store::load`] replays them onto the snapshot.
//!
//! Each tick goes into a segment with the state hash of the world after it, so a replay is
//! checked tick by tick: a build that steps the world differently is found at the first tick it
//! differs, and nothing from there is trusted: the world is kept as of the tick before
//! ([`Loaded::diverged`](crate::Loaded)).
//!
//! **What a crash loses.** Ticks go to the journal on the writer thread; it flushes what it
//! holds once [`JOURNAL_FLUSH`] has passed since the last flush (at the next tick appended, or
//! when [`Journal::flush`] is called). A crash loses the ticks appended since the last flush and
//! those still on their way to the writer: about that long of play, never a whole save interval.
//! A segment is put whole or not at all ([`Backend::put`](crate::Backend) is atomic), so a crash
//! leaves no half segment: a segment that does not read as one is damage, and loading stops on
//! it rather than silently starting from the tick before.
//!
//! ```text
//! journal/<first tick>-<last tick>.seg    magic "INTJ", format (u32 LE), then for each tick:
//!                                          tick (u64 LE), state hash after it (u64 LE),
//!                                          input length (u32 LE), the postcard TickInput
//! ```
//!
//! Both ticks in the name are of inputs: the tick each input is for (the world's tick when it
//! is applied). Ticks in one segment are contiguous, and segments follow each other without a
//! gap; a gap is damage.

use std::io;
use std::time::{Duration, Instant};

use integra_kernel::{Game, Partition, StateHash, TickInput};

use crate::store::{Store, Stored};

/// How long the journal holds ticks before putting them as a segment: what a crash loses.
pub const JOURNAL_FLUSH: Duration = Duration::from_secs(1);

const MAGIC: &[u8; 4] = b"INTJ";
/// 3: the state hash after a tick is the kernel's hash of section digests (`StateHash`), no
/// longer a hash of the snapshot bytes whole.
const FORMAT: u32 = 3;
const SEGMENT_SUFFIX: &str = ".seg";

/// One tick for the journal, taken on the simulation thread: its input encoded, and the hash
/// of the world after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalTick {
    tick: u64,
    hash: StateHash,
    input: Vec<u8>,
}

impl JournalTick {
    /// `input` as applied to produce `after`.
    pub fn of<G: Game>(input: &TickInput<G::Command>, after: &Partition<G>) -> io::Result<JournalTick> {
        JournalTick::hashed(input, after.hash())
    }

    /// `input` as applied to produce a world whose state hash is `hash` (taken already).
    pub fn hashed<C: serde::Serialize>(input: &TickInput<C>, hash: StateHash) -> io::Result<JournalTick> {
        Ok(JournalTick::new(input.tick, hash, postcard::to_allocvec(input).map_err(io::Error::other)?))
    }

    /// From parts taken elsewhere (a recording's capture of the same tick): `input` as postcard
    /// bytes, `hash` of the world after it.
    pub fn new(tick: u64, hash: StateHash, input: Vec<u8>) -> JournalTick {
        JournalTick { tick, hash, input }
    }

    /// The tick the input is for.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// The state hash of the world after it.
    pub fn hash(&self) -> StateHash {
        self.hash
    }

    pub fn input<G: Game>(&self) -> Result<TickInput<G::Command>, String> {
        postcard::from_bytes(&self.input).map_err(|e| format!("tick {}: {e}", self.tick))
    }
}

/// A partition's journal under its holder's epoch, kept by the writer thread: ticks appended
/// as they are stepped, put as segments every [`JOURNAL_FLUSH`], and the saves of the same
/// partition ([`Journal::save`]), so that what a snapshot covers is not journaled after it.
pub struct Journal {
    store: Store,
    pending: Vec<JournalTick>,
    /// The tick the next appended input must be for, once one was appended.
    next: Option<u64>,
    last_flush: Instant,
}

impl Journal {
    pub fn new(store: Store) -> Journal {
        Journal { store, pending: Vec::new(), next: None, last_flush: Instant::now() }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Ticks appended and not yet put.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Append a tick (the one after the last appended), and put a segment if [`JOURNAL_FLUSH`]
    /// has passed since the last.
    pub fn append(&mut self, tick: JournalTick) -> io::Result<()> {
        if let Some(next) = self.next
            && tick.tick != next
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("journal of {}: tick {} appended where {next} was expected", self.store, tick.tick),
            ));
        }
        self.next = Some(tick.tick + 1);
        self.pending.push(tick);
        if self.last_flush.elapsed() >= JOURNAL_FLUSH {
            self.flush()?;
        }
        Ok(())
    }

    /// Put every pending tick as one segment (nothing, if none is pending).
    pub fn flush(&mut self) -> io::Result<()> {
        self.last_flush = Instant::now();
        let Some((first, last)) = self.pending.first().zip(self.pending.last()) else {
            return Ok(());
        };
        let key = segment_key(&self.store.epoch_prefix(), first.tick, last.tick);
        self.store.backend().put(&key, &encode_segment(&self.pending))?;
        self.pending.clear();
        Ok(())
    }

    /// Save a snapshot of the same partition ([`Stored::write`]): pending ticks it covers are
    /// dropped (its retention drops the segments before it).
    pub fn save(&mut self, stored: &Stored) -> io::Result<()> {
        stored.write(&self.store)?;
        self.pending.retain(|t| t.tick >= stored.tick());
        Ok(())
    }
}

/// `<epoch prefix>journal/<first>-<last>.seg`.
pub(crate) fn segment_key(epoch_prefix: &str, first: u64, last: u64) -> String {
    format!("{epoch_prefix}journal/{first:020}-{last:020}{SEGMENT_SUFFIX}")
}

/// The first and last tick a segment's file name says it holds.
pub(crate) fn segment_ticks(name: &str) -> Option<(u64, u64)> {
    let (first, last) = name.strip_suffix(SEGMENT_SUFFIX)?.split_once('-')?;
    Some((first.parse().ok()?, last.parse().ok()?))
}

pub(crate) fn encode_segment(ticks: &[JournalTick]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + ticks.iter().map(|t| 20 + t.input.len()).sum::<usize>());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT.to_le_bytes());
    for tick in ticks {
        out.extend_from_slice(&tick.tick.to_le_bytes());
        out.extend_from_slice(&tick.hash.0.to_le_bytes());
        out.extend_from_slice(&(tick.input.len() as u32).to_le_bytes());
        out.extend_from_slice(&tick.input);
    }
    out
}

/// The ticks a segment holds, if it is one: `(first, last)` as its name says, which its contents
/// must agree with.
pub(crate) fn decode_segment(bytes: &[u8], (first, last): (u64, u64)) -> Result<Vec<JournalTick>, String> {
    if bytes.get(..4) != Some(MAGIC) {
        return Err("not a journal segment".into());
    }
    let format = bytes.get(4..8).map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")));
    if format != Some(FORMAT) {
        return Err(format!("journal format {format:?}, this build reads {FORMAT}"));
    }
    let mut ticks = Vec::new();
    let mut at = 8;
    while at < bytes.len() {
        let head = bytes.get(at..at + 20).ok_or("truncated")?;
        let tick = u64::from_le_bytes(head[..8].try_into().expect("eight bytes"));
        let hash = StateHash(u64::from_le_bytes(head[8..16].try_into().expect("eight bytes")));
        let len = u32::from_le_bytes(head[16..].try_into().expect("four bytes")) as usize;
        let input = bytes.get(at + 20..at + 20 + len).ok_or("truncated")?.to_vec();
        let expected = ticks.last().map_or(first, |t: &JournalTick| t.tick + 1);
        if tick != expected {
            return Err(format!("holds tick {tick} where {expected} was expected"));
        }
        ticks.push(JournalTick { tick, hash, input });
        at += 20 + len;
    }
    match ticks.last() {
        Some(end) if end.tick == last => Ok(ticks),
        Some(end) => Err(format!("ends at tick {} where its name says {last}", end.tick)),
        None => Err("holds no tick".into()),
    }
}
