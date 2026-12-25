//! Lossless deltas of authorized snapshots. Encode only after coalescing states; decode before
//! coalescing them, so dropped presentation samples never break the wire baseline.
//!
//! Over a transport that delivers every state in order (a WebSocket) a delta references the last
//! state sent. Over one that may lose states or deliver them out of order (WebTransport, each
//! state on its own) it references the newest state the client acknowledged
//! ([`Baseline::Acknowledged`]): the encoder keeps the last [`BASELINES`] states it sent and the
//! decoder the last it decoded, so the one referenced is always held on both sides, and a state
//! whose baseline has gone goes whole.
//!
//! **What encoding a state costs follows what changed in it.** The encoder is handed each
//! snapshot as a [`Cut`], shared with whoever made it: it keeps it to reference without copying
//! it, compares only the sections its maker does not already know to be the same (`crate::delta`),
//! and writes the message from its parts as they lie, with storage it keeps from state to state
//! (the delta, a whole state's compressed payload, LZ4's table).
//!
//! **A delta is coded by what the states before it taught** ([`Learned`]: how likely each field is to
//! change, and by how much). That is kept with each state, at both ends, as its snapshot is: a
//! delta begins with what its baseline's left, so a state lost on the way taught neither end
//! anything the other does not know.
use std::collections::VecDeque;
use std::sync::Arc;

use lz4_flex::block::{CompressTable, compress_into, compress_into_with_table, get_maximum_output_size};
use serde::ser::SerializeSeq;
use serde::{Deserialize, Serialize, Serializer};

use crate::cut::Cut;
use crate::delta::{Delta, Learned};
use crate::weights::Weights;
use crate::{DecodeError, ServerMsg, StateMsg, Travel};

/// A bounded presentation queue. Wire deltas must be decoded before insertion. Every state is
/// kept, up to [`MAX_INBOX_STATES`] (the oldest go first), with its [`Arrival`]: after a stall
/// the link delivers what it held back all at once, and the client's timeline plays that path
/// through instead of jumping to its end. Control messages are preserved in order.
/// Content messages are not kept: [`StateDecoder::decode`] has already put their nodes in the
/// store, in order, so there is nothing left for a frame to do with them.
#[derive(Default)]
pub struct StateInbox(VecDeque<(ServerMsg, Arrival)>);

/// How a message reached a client: when (the client's clock, ms) and its bytes on the wire (as
/// encoded, before a delta was applied or anything decompressed).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Arrival {
    pub at: f64,
    pub wire: usize,
}

/// The most states a [`StateInbox`] holds between two drains: over two seconds of them at the
/// server's fastest state rate (one a tick at 60 Hz), more than a timeline catches up through.
pub const MAX_INBOX_STATES: usize = 128;

impl StateInbox {
    pub fn push(&mut self, message: ServerMsg, arrived: Arrival) -> Result<(), DecodeError> {
        if matches!(message, ServerMsg::Content(_)) {
            return Ok(());
        }
        if matches!(message, ServerMsg::State(_)) {
            if self.0.iter().filter(|(m, _)| matches!(m, ServerMsg::State(_))).count() >= MAX_INBOX_STATES {
                let first = self.0.iter().position(|(m, _)| matches!(m, ServerMsg::State(_))).unwrap();
                self.0.remove(first);
            }
        } else if self.0.iter().filter(|(m, _)| !matches!(m, ServerMsg::State(_))).count() >= 8 {
            return Err(bad("too many pending control messages"));
        }
        self.0.push_back((message, arrived));
        Ok(())
    }
    pub fn drain(&mut self) -> Vec<(ServerMsg, Arrival)> {
        self.0.drain(..).collect()
    }
}

pub const MAX_SNAPSHOT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StateCompression {
    None,
    #[default]
    Lz4,
}

/// Bytes shorter than this are sent as they are: LZ4 cannot make them worth its header.
pub(crate) const COMPRESS_FROM: usize = 64;

/// `bytes` compressed as `compression` asks, when that makes them smaller (from
/// [`COMPRESS_FROM`] bytes on), with how they ended up: a state's payload, a content node's bytes.
pub(crate) fn pack(bytes: Vec<u8>, compression: StateCompression) -> (Vec<u8>, StateCompression) {
    if compression == StateCompression::Lz4 && bytes.len() >= COMPRESS_FROM {
        let compressed = lz4_flex::compress_prepend_size(&bytes);
        if compressed.len() < bytes.len() {
            return (compressed, StateCompression::Lz4);
        }
    }
    (bytes, StateCompression::None)
}

/// What [`pack`] made of `what`, as it was: at most `limit` bytes, and refused before anything is
/// inflated when the bytes that came are more than that already, or say they inflate to more.
pub(crate) fn unpack(
    bytes: Vec<u8>,
    compression: StateCompression,
    limit: usize,
    what: &str,
) -> Result<Vec<u8>, DecodeError> {
    if bytes.len() > limit {
        return Err(DecodeError(format!("{what} too large")));
    }
    match compression {
        StateCompression::None => Ok(bytes),
        StateCompression::Lz4 => {
            let header = bytes.get(..4).ok_or_else(|| bad("truncated LZ4 size"))?;
            let len = u32::from_le_bytes(header.try_into().expect("four bytes")) as usize;
            if len > limit {
                return Err(DecodeError(format!("inflated {what} too large")));
            }
            let mut inflated = vec![0; len];
            let written = lz4_flex::block::decompress_into(&bytes[4..], &mut inflated)
                .map_err(|_| DecodeError(format!("invalid LZ4 {what}")))?;
            if written != len {
                return Err(bad("incorrect LZ4 size"));
            }
            Ok(inflated)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateUpdate {
    /// This state's number: one more than the encoder's last, across resets.
    pub id: u64,
    /// None: the payload is the whole snapshot. Otherwise it is how the snapshot's fields differ
    /// from those of the state numbered `base` (`crate::delta`), which the decoder holds: the last
    /// one sent ([`Baseline::Sent`]), or one the client acknowledged ([`Baseline::Acknowledged`]).
    pub base: Option<u64>,
    pub ack: u32,
    pub asked: u32,
    pub queued: u16,
    pub buffered_ms: f32,
    pub travel: Travel,
    /// Of a whole snapshot: a delta is as short as it gets.
    pub compression: StateCompression,
    #[serde(with = "integra_kernel::bytes")]
    pub payload: Vec<u8>,
    /// [`StateMsg::signals`], as they are (never a delta), each part with the state it was first
    /// sent with: states that may be lost carry again those of the states not acknowledged yet,
    /// and the decoder hands on only what the states it decoded before did not carry.
    pub signals: Vec<Said>,
}

/// Signals a state carries ([`StateUpdate::signals`]): `bytes` (batches, as
/// `integra_kernel::Signals::encode` writes them) first sent with the state numbered `state`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Said {
    pub state: u64,
    #[serde(with = "integra_kernel::bytes")]
    pub bytes: Vec<u8>,
}

/// What a delta references ([`StateEncoder`]).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Baseline {
    /// The last state encoded: the transport delivers every state, in order (a WebSocket).
    #[default]
    Sent,
    /// The newest state the client acknowledged ([`StateEncoder::acknowledge`],
    /// `ClientMsg::Ack`): states may be lost or overtaken (WebTransport), so only one the client
    /// is known to hold will do. It is kept until a newer one is acknowledged while still kept
    /// (one of the last [`BASELINES`] encoded), so a link whose acknowledgements come late goes on
    /// with deltas against an older baseline rather than whole states. Each state carries again
    /// the signals of those sent after it.
    Acknowledged,
}

/// The most states a [`Baseline::Acknowledged`] encoder keeps to reference besides the one
/// acknowledged, and a decoder besides the newest one referenced: an acknowledgement of a state
/// older than these comes too late to be used.
pub const BASELINES: usize = 32;

/// A state encoded and kept ([`StateEncoder`]): its number, its snapshot (the one its maker
/// handed over, not a copy), what the states up to it taught and the signals first sent with it.
struct Kept {
    id: u64,
    cut: Arc<Cut>,
    learned: Learned,
    signals: Vec<u8>,
}

/// A state decoded and kept ([`StateDecoder`]): its number, its snapshot and what the states up to
/// it taught.
#[derive(Default)]
struct Decoded {
    id: u64,
    snapshot: Vec<u8>,
    learned: Learned,
}

/// What a state says besides its snapshot and its signals ([`StateEncoder::encode_cut`]): as
/// [`StateMsg`]'s fields of the same names.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Head {
    pub ack: u32,
    pub asked: u32,
    pub queued: u16,
    pub buffered_ms: f32,
    pub travel: Travel,
}

/// The most storage an encoder keeps from one state to the next for a delta and for a whole state
/// compressed, each: a state that took more (a whole view of a large world) gives it back.
const SCRATCH: usize = 256 * 1024;

#[derive(Default)]
/// Encodes each state as a delta against a baseline the client holds ([`Baseline`]). A full state
/// goes out first, after [`StateEncoder::reset`] (a `Resync`, a move, another world), when the
/// baseline is gone, and when a delta would not be smaller.
pub struct StateEncoder {
    /// The states that may be referenced, oldest first: the last one ([`Baseline::Sent`]), or
    /// those from the newest acknowledged on ([`Baseline::Acknowledged`]).
    kept: VecDeque<Kept>,
    id: u64,
    baseline: Baseline,
    /// The newest state the client said it holds.
    acknowledged: u64,
    /// The last delta: storage for the next one's.
    delta: Delta,
    packer: Packer,
}

impl StateEncoder {
    /// An encoder whose deltas reference `baseline`.
    pub fn new(baseline: Baseline) -> Self {
        Self { baseline, ..Self::default() }
    }

    pub fn baseline(&self) -> Baseline {
        self.baseline
    }

    /// Start again from a full state: the client lost its baseline (`Resync`), or the states
    /// that follow are of another world (their signals go with them: those of states not yet
    /// acknowledged are not sent again).
    pub fn reset(&mut self) {
        self.kept.clear();
    }

    /// The client holds the state numbered `id` (`ClientMsg::Ack`): the states before it are
    /// never referenced again. An id older than the one acknowledged, or no longer (or not yet)
    /// kept, is ignored: the one acknowledged before stays the baseline.
    pub fn acknowledge(&mut self, id: u64) {
        if id > self.acknowledged && self.kept.iter().any(|k| k.id == id) {
            self.acknowledged = id;
            while self.kept.front().is_some_and(|k| k.id < id) {
                self.kept.pop_front();
            }
        }
    }

    /// The newest state acknowledged ([`StateEncoder::acknowledge`]; 0: none).
    pub fn acknowledged_id(&self) -> u64 {
        self.acknowledged
    }

    /// The number the next state encoded will have.
    pub fn next_id(&self) -> u64 {
        self.id + 1
    }

    /// With [`Baseline::Sent`], the caller must send the resulting frame in order, or reset this
    /// encoder: snapshots discarded before this call never become delta baselines. `travel` goes
    /// with it (the state's own is the simulation's, which knows none of it). For whoever holds
    /// a state as a message: its snapshot is copied to be kept, and read once to find its
    /// sections ([`Cut::new`]); a server hands over what it cut ([`StateEncoder::encode_cut`]).
    pub fn encode(&mut self, state: &StateMsg, travel: Travel) -> Vec<u8> {
        self.encode_cut(&Arc::new(Cut::new(state.snapshot.clone())), Head::of(state, travel), &state.signals, None)
    }

    /// The state whose snapshot is `cut`, saying `head` and carrying `signals` (a server's writer
    /// gathers those of every tick since the last state it wrote, whatever states it dropped
    /// meanwhile), encoded as [`StateEncoder::encode`] does; where the bytes went if given
    /// `weights` (replaced). The cut is kept as it is, shared, for later states to reference, and
    /// of it and its baseline only the sections not known to be the same are read (`crate::delta`).
    pub fn encode_cut(
        &mut self,
        cut: &Arc<Cut>,
        head: Head,
        signals: &[u8],
        mut weights: Option<&mut Weights>,
    ) -> Vec<u8> {
        let reference = match self.baseline {
            Baseline::Sent => self.kept.back_mut(),
            Baseline::Acknowledged => self.kept.front_mut().filter(|k| k.id == self.acknowledged),
        };
        let snapshot = cut.snapshot();
        let (mut base, mut learned) = (None, Learned::default());
        if let Some(reference) = reference {
            learned = match self.baseline {
                // No other state is coded against it.
                Baseline::Sent => std::mem::take(&mut reference.learned),
                Baseline::Acknowledged => reference.learned.clone(),
            };
            let coded = self.delta.encode(&reference.cut, cut, &mut learned, weights.as_deref_mut());
            if coded && self.delta.coded.len() + 10 < snapshot.len() {
                base = Some(reference.id);
            }
        }
        self.id += 1;
        let (payload, compression, unpacked) = if base.is_some() {
            (&self.delta.coded[..], StateCompression::None, self.delta.coded.len())
        } else {
            learned = Learned::default();
            if let Some(weights) = weights.as_deref_mut() {
                weights.whole(cut);
            }
            let (payload, compression) = self.packer.pack(snapshot);
            (payload, compression, snapshot.len())
        };
        // What the client may not have yet: the signals of every state kept after the one it
        // acknowledged (none with `Sent`: the last one was delivered), then this one's.
        let said = Signals {
            kept: &self.kept,
            after: (self.baseline == Baseline::Acknowledged).then_some(self.acknowledged),
            state: self.id,
            bytes: signals,
        };
        let room = payload.len() + said.parts().map(|(_, bytes)| bytes.len() + 16).sum::<usize>() + 64;
        let update = Update {
            id: self.id,
            base,
            ack: head.ack,
            asked: head.asked,
            queued: head.queued,
            buffered_ms: head.buffered_ms,
            travel: head.travel,
            compression,
            payload: Bytes(payload),
            signals: said,
        };
        let bytes = postcard::to_extend(&AsServerMsg(update), Vec::with_capacity(room))
            .expect("encoding to memory cannot fail");
        // The storage of the state let go holds the next one's signals: the oldest kept, but
        // never the one acknowledged.
        let keep = match self.baseline {
            Baseline::Sent => 1,
            Baseline::Acknowledged => BASELINES + 1,
        };
        let mut kept = if self.kept.len() >= keep {
            let oldest = match self.kept.front() {
                Some(front) if self.baseline == Baseline::Acknowledged && front.id == self.acknowledged => 1,
                _ => 0,
            };
            self.kept.remove(oldest).expect("kept").signals
        } else {
            Vec::new()
        };
        kept.clear();
        if self.baseline == Baseline::Acknowledged {
            kept.extend_from_slice(signals);
        }
        self.kept.push_back(Kept { id: self.id, cut: Arc::clone(cut), learned, signals: kept });
        if self.delta.coded.capacity() > SCRATCH {
            self.delta.coded = Vec::new();
        }
        self.packer.trim();
        if let Some(weights) = weights {
            weights.full = base.is_none();
            weights.payload = unpacked;
            weights.wire = bytes.len();
        }
        bytes
    }
}

impl Head {
    /// What `state` says, with how it travelled.
    pub fn of(state: &StateMsg, travel: Travel) -> Head {
        Head { ack: state.ack, asked: state.asked, queued: state.queued, buffered_ms: state.buffered_ms, travel }
    }
}

/// [`pack`] for an encoder's whole states, one after another: the same bytes, written to storage it
/// keeps, with LZ4's table kept too (cleared for each, not made again).
#[derive(Default)]
struct Packer {
    /// The table of a payload under `u16::MAX` bytes: the kind LZ4 picks for those, so what it
    /// writes is what [`pack`] would.
    table: Option<CompressTable>,
    packed: Vec<u8>,
}

impl Packer {
    fn pack<'a>(&'a mut self, bytes: &'a [u8]) -> (&'a [u8], StateCompression) {
        if bytes.len() >= COMPRESS_FROM {
            let room = 4 + get_maximum_output_size(bytes.len());
            if self.packed.len() < room {
                self.packed.resize(room, 0);
            }
            self.packed[..4].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
            let out = &mut self.packed[4..room];
            let written = if bytes.len() < u16::MAX as usize {
                compress_into_with_table(bytes, out, self.table.get_or_insert_with(CompressTable::small))
            } else {
                compress_into(bytes, out)
            };
            let len = 4 + written.expect("room for the most LZ4 writes");
            if len < bytes.len() {
                return (&self.packed[..len], StateCompression::Lz4);
            }
        }
        (bytes, StateCompression::None)
    }

    fn trim(&mut self) {
        if self.packed.capacity() > SCRATCH {
            self.packed = Vec::new();
        }
    }
}

/// Where [`ServerMsg::Update`] is among [`ServerMsg`]'s variants: what its encoding starts with.
const UPDATE: u32 = 6;

/// A [`ServerMsg::Update`] written from its parts where they lie (the payload in the encoder's
/// storage, each state's signals where it keeps them): the bytes [`crate::encode`] writes of the
/// message, without making it.
struct AsServerMsg<'a>(Update<'a>);

impl Serialize for AsServerMsg<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_newtype_variant("ServerMsg", UPDATE, "Update", &self.0)
    }
}

/// [`StateUpdate`], field for field, of borrowed parts.
#[derive(Serialize)]
struct Update<'a> {
    id: u64,
    base: Option<u64>,
    ack: u32,
    asked: u32,
    queued: u16,
    buffered_ms: f32,
    travel: Travel,
    compression: StateCompression,
    payload: Bytes<'a>,
    signals: Signals<'a>,
}

/// Bytes written as a `Vec<u8>` is: their count, then all of them at once.
struct Bytes<'a>(&'a [u8]);

impl Serialize for Bytes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(self.0)
    }
}

/// [`StateUpdate::signals`]: those of every state kept after `after` (`None`: of none), then
/// `bytes`, first sent with `state`; a part with nothing in it is left out.
struct Signals<'a> {
    kept: &'a VecDeque<Kept>,
    after: Option<u64>,
    state: u64,
    bytes: &'a [u8],
}

impl<'a> Signals<'a> {
    fn parts(&self) -> impl Iterator<Item = (u64, &'a [u8])> {
        let after = if integra_kernel::fault!("protocol.unacked_signals_not_resent") { None } else { self.after };
        let earlier = self.kept.iter().filter(move |k| after.is_some_and(|after| k.id > after));
        earlier.map(|k| (k.id, &k.signals[..])).chain([(self.state, self.bytes)]).filter(|(_, bytes)| !bytes.is_empty())
    }
}

impl Serialize for Signals<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.parts().count()))?;
        for (state, bytes) in self.parts() {
            seq.serialize_element(&SaidPart { state, bytes: Bytes(bytes) })?;
        }
        seq.end()
    }
}

/// [`Said`], of borrowed bytes.
#[derive(Serialize)]
struct SaidPart<'a> {
    state: u64,
    bytes: Bytes<'a>,
}

/// Decodes the states a [`StateEncoder`] encoded. Over a transport that keeps order and loses
/// nothing, [`StateDecoder::decode`]; over one that may lose or reorder states,
/// [`StateDecoder::accept`], which keeps the last [`BASELINES`] states decoded, and the newest one
/// a delta referenced, for deltas to reference, and drops a state older than one already decoded.
#[derive(Default)]
pub struct StateDecoder {
    /// The states decoded that a delta may reference, oldest first.
    kept: VecDeque<Decoded>,
    /// The newest state decoded.
    id: Option<u64>,
    /// The newest state a delta referenced: the encoder's baseline, kept until a newer one is.
    pinned: u64,
}

impl StateDecoder {
    /// Invalid deltas invalidate the baseline. A subsequent full state always recovers it. A
    /// state older than one decoded already is an error here: the transport keeps order.
    ///
    /// A [`ServerMsg::Content`] is taken in here, in wire order: its nodes go into this process's
    /// content store ([`crate::receive_content`]) before any later state is decoded, so whatever
    /// restores those states finds what they name. A node that is not what its name says is
    /// refused (an error; the baseline is untouched).
    pub fn decode(&mut self, message: ServerMsg) -> Result<ServerMsg, DecodeError> {
        self.accept(message)?.ok_or_else(|| bad("stale state"))
    }

    /// [`StateDecoder::decode`] for a transport that may lose states or deliver them out of
    /// order: a state older than one decoded already came too late, and is `None`. Its signals
    /// are not lost: the states after it carry them again until it is acknowledged
    /// ([`Baseline::Acknowledged`]).
    pub fn accept(&mut self, message: ServerMsg) -> Result<Option<ServerMsg>, DecodeError> {
        if let ServerMsg::Content(nodes) = &message {
            crate::receive_content(nodes)?;
            return Ok(Some(message));
        }
        let ServerMsg::Update(update) = message else { return Ok(Some(message)) };
        if self.id.is_some_and(|id| update.id <= id) {
            return Ok(None);
        }
        let result = self.apply(update);
        if result.is_err() {
            self.kept.clear();
            self.id = None;
        }
        result.map(Some)
    }

    /// The newest state decoded, which a client acknowledges (`ClientMsg::Ack`).
    pub fn newest(&self) -> Option<u64> {
        self.id
    }

    fn apply(&mut self, update: StateUpdate) -> Result<ServerMsg, DecodeError> {
        let reference = match update.base {
            Some(base) => Some(self.kept.iter().position(|k| k.id == base).ok_or_else(|| bad("missing delta baseline"))?),
            None => None,
        };
        let said: usize = update.signals.iter().map(|s| s.bytes.len()).sum();
        if said > MAX_SNAPSHOT_BYTES {
            return Err(bad("signals too large"));
        }
        let payload = unpack(update.payload, update.compression, MAX_SNAPSHOT_BYTES, "state payload")?;
        // Reconstruct separately: a malformed delta never partly modifies a baseline.
        let (snapshot, learned) = match reference {
            Some(at) => {
                let mut learned = self.kept[at].learned.clone();
                (crate::delta::decode(&self.kept[at].snapshot, &payload, &mut learned)?, learned)
            }
            None => (payload, Learned::default()),
        };
        // What the states decoded before carried is not handed on again.
        let after = if integra_kernel::fault!("protocol.signals_handed_on_twice") { 0 } else { self.id.unwrap_or(0) };
        let mut signals = Vec::with_capacity(said);
        for part in update.signals.iter().filter(|s| s.state > after) {
            signals.extend_from_slice(&part.bytes);
        }
        // Never referenced again: states before the baseline this one was encoded against (the
        // encoder's baselines only move forward), and past the most kept.
        if let Some(base) = update.base {
            self.pinned = self.pinned.max(base);
            while self.kept.front().is_some_and(|k| k.id < self.pinned) {
                self.kept.pop_front();
            }
        }
        let mut kept = if self.kept.len() > BASELINES {
            let oldest = usize::from(self.kept.front().is_some_and(|k| k.id == self.pinned));
            self.kept.remove(oldest).expect("kept")
        } else {
            Decoded::default()
        };
        kept.id = update.id;
        kept.snapshot.clone_from(&snapshot);
        kept.learned = learned;
        self.kept.push_back(kept);
        self.id = Some(update.id);
        Ok(ServerMsg::State(StateMsg {
            ack: update.ack,
            asked: update.asked,
            queued: update.queued,
            buffered_ms: update.buffered_ms,
            travel: update.travel,
            snapshot,
            signals,
        }))
    }
}

/// What a client does with each message off the wire before its frame loop sees it: decoded
/// ([`StateDecoder::accept`], which takes content in and drops a state that came too late), and
/// when that fails, a [`ClientMsg::Resync`](crate::ClientMsg::Resync) asked for once: none
/// again until a state decodes, which after a failure is a whole one (the decoder let go of every
/// baseline), so a burst of deltas that cannot apply costs the server one full state, not one
/// each.
#[derive(Default)]
pub struct Inbound {
    decoder: StateDecoder,
    resync_pending: bool,
}

/// What became of a message [`Inbound::take`] was given.
pub enum Taken {
    /// Decoded: a state, content taken into the store, anything else as it is.
    Message(ServerMsg),
    /// A state older than one decoded already (over a transport that may reorder them): of no
    /// use.
    Stale,
    /// It could not be decoded or applied; `resync` says to ask for a whole state (the first
    /// failure since a state decoded).
    Failed { error: DecodeError, resync: bool },
}

impl Inbound {
    /// Take in a message as it was decoded off the wire.
    pub fn take(&mut self, message: Result<ServerMsg, DecodeError>) -> Taken {
        match message.and_then(|message| self.decoder.accept(message)) {
            Ok(Some(message)) => {
                if matches!(message, ServerMsg::State(_)) {
                    self.resync_pending = integra_kernel::fault!("protocol.resync_asked_only_once");
                }
                Taken::Message(message)
            }
            Ok(None) => Taken::Stale,
            Err(error) => Taken::Failed { error, resync: !std::mem::replace(&mut self.resync_pending, true) },
        }
    }

    /// The newest state decoded, which a client acknowledges (`ClientMsg::Ack`).
    pub fn newest(&self) -> Option<u64> {
        self.decoder.newest()
    }
}

fn bad(reason: &str) -> DecodeError {
    DecodeError(reason.into())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use integra_kernel::bytemuck::{Pod, Zeroable};
    use integra_kernel::{Component, Schema, View, World};

    use super::*;

    #[derive(Clone, Copy, Serialize, Deserialize)]
    #[repr(C)]
    struct Moving(u64);
    unsafe impl Zeroable for Moving {}
    unsafe impl Pod for Moving {}
    impl Component for Moving {
        const NAME: &'static str = "test.Moving";
    }

    #[derive(Clone, Copy, Serialize, Deserialize)]
    #[repr(C)]
    struct Still(u64);
    unsafe impl Zeroable for Still {}
    unsafe impl Pod for Still {}
    impl Component for Still {
        const NAME: &'static str = "test.Still";
    }

    fn state(world: &World) -> StateMsg {
        StateMsg {
            ack: 0,
            asked: 0,
            queued: 0,
            buffered_ms: 0.0,
            travel: Travel::default(),
            snapshot: world.snapshot().into_bytes(),
            signals: Vec::new(),
        }
    }

    #[test]
    fn weights_say_which_component_and_entity_the_bytes_are_for() {
        let mut world = World::new(Arc::new(Schema::builder().component::<Moving>(View::Always).component::<Still>(View::Always).build()));
        let ids: Vec<_> = (0..50).map(|_| world.spawn()).collect();
        for (i, &e) in ids.iter().enumerate() {
            world.insert(e, Moving(i as u64));
            world.insert(e, Still(i as u64 * 7));
        }
        let mut encoder = StateEncoder::default();
        let mut weights = Weights { by_entity: true, ..Weights::default() };
        let travel = Travel { held_ms: 3.5, link_ms: 20.0 };
        let mut weighed = |world: &World, weights: &mut Weights| {
            let state = state(world);
            let head = Head::of(&state, travel);
            encoder.encode_cut(&Arc::new(Cut::new(state.snapshot)), head, &state.signals, Some(weights))
        };
        let first = weighed(&world, &mut weights);
        assert!(weights.full);
        let carried = |weights: &Weights| weights.other + weights.columns.iter().map(|c| c.payload).sum::<f64>();
        assert_eq!((carried(&weights) as usize, weights.payload), (weights.snapshot, weights.snapshot), "a whole state is all of it");
        assert_eq!(weights.wire, first.len());
        let names = Cut::new(state(&world).snapshot).column_names();
        let column = |weights: &Weights, name: &str| {
            weights.columns[names.iter().position(|n| n == name).unwrap_or_else(|| panic!("no column {name}"))]
        };
        assert!(column(&weights, "test.Moving").snapshot > 50 * 16);

        // Only one entity's moving value changes: the delta's bytes are its, in that column.
        world.get_mut::<Moving>(ids[17]).unwrap().0 = 0xFFFF_FFFF_FFFF;
        let second = weighed(&world, &mut weights);
        assert!(!weights.full);
        let moving = column(&weights, "test.Moving");
        assert!(moving.payload > 5.0 && moving.payload < 14.0, "{moving:?}");
        assert_eq!(column(&weights, "test.Still").payload, 0.0, "nothing of the still column changed");
        assert!((carried(&weights) - weights.payload as f64).abs() < 1.0, "{} of {}", carried(&weights), weights.payload);
        assert!(weights.entities[&ids[17].0] > 3.0 && weights.entities[&ids[17].0] <= moving.payload);
        assert_eq!(weights.entities.keys().copied().collect::<Vec<_>>(), vec![ids[17].0]);
        assert!(weights.payload < weights.snapshot);

        // The travel arrives with the state.
        let mut decoder = StateDecoder::default();
        decoder.decode(crate::decode(&first).unwrap()).unwrap();
        let ServerMsg::State(decoded) = decoder.decode(crate::decode(&second).unwrap()).unwrap() else { panic!() };
        assert_eq!(decoded.snapshot, state(&world).snapshot);
        assert_eq!(decoded.travel, travel);
    }
}
