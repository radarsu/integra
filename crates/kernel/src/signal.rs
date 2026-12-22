//! Signals: what happened during a tick, for whoever shows it, never state.
//!
//! A rule that does something worth seeing or hearing (an explosion, a blow landing, words said)
//! *emits* a typed, plain-data [`Signal`] ([`World::emit`]) instead of leaving an entity in the
//! world for clients to find. Signals are not world state:
//!
//! - they are outside snapshots, state hashes, documents and the prediction's comparison
//!   (`World::holds`, `World::subset`), so a client that predicted the world right but a signal
//!   differently replays nothing;
//! - they never allocate an [`EntityId`], so a wrongly predicted one shifts no id after it;
//! - a world holds only the signals of the tick it last stepped ([`World::signals`]): the next
//!   step starts with none, and a restored world has none.
//!
//! No rule may read one to decide anything: they are the tick's output, not its input. (A rule
//! may [edit](World::edit_signals) what it emitted earlier in the same tick: one blow that both
//! knocked and harmed is one signal.) They are emitted by the rules in a fixed order, so they
//! are a pure function of the ticks: a replay of a recording emits the same ones, and recordings
//! need nothing for them.
//!
//! A signal kind is registered with the schema like a component ([`SchemaBuilder::signal`],
//! `Rules::signal`): its name, version and size are in the schema's fingerprint. Each signal says
//! which entities it is about ([`Signal::parties`]: the one who struck and the one struck, who
//! set it off), and the kernel numbers it among the signals of its kind about the same parties in
//! its tick ([`SignalKey::ordinal`]). Its [`SignalKey`] (tick, kind, parties, ordinal) is stable:
//! the same rules emit the same keys wherever the same tick is stepped, which is how a client
//! tells a signal it predicted from the one a server confirms (`integra_client`).
//!
//! Drivers carry signals: a server sends each client the signals of every tick since its last
//! state, through the game's view ([`ReplicationView::signal`](crate::ReplicationView::signal)),
//! encoded with [`Signals::encode`] and read back with [`Signals::decode`].
//!
//! [`SchemaBuilder::signal`]: crate::SchemaBuilder::signal
//! [`World::emit`]: crate::World::emit
//! [`World::signals`]: crate::World::signals
//! [`World::edit_signals`]: crate::World::edit_signals

use std::any::TypeId;

use bytemuck::Pod;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::component::Schema;
use crate::id::EntityId;

/// Something that happened in a tick, for whoever shows it (see the [module docs](self)).
pub trait Signal: Pod + Serialize + DeserializeOwned + Send + Sync + 'static {
    /// The stable schema name, namespaced by the game (`"game.Burst"`).
    const NAME: &'static str;
    /// Bump when the layout or meaning changes.
    const VERSION: u32 = 1;
    /// Whether it is for the driver alone (analytics: [`crate::analytics::Fact`]), never sent to a
    /// client ([`Signals::without_private`]).
    const PRIVATE: bool = false;
    /// Whether it is for whoever plays its first [party](Signal::parties) and no other client,
    /// whatever a game's view says ([`Signals::own_to`]).
    const OWN: bool = false;
    /// The entities it is about (who struck and who was struck, who set it off), or
    /// [`EntityId::NONE`]: part of its [`SignalKey`], and what a client asks to tell whether it is
    /// its own to predict. Must depend on nothing but the value.
    fn parties(&self) -> [EntityId; 2];
}

/// What the schema knows about one registered signal kind.
pub struct SignalInfo {
    pub name: &'static str,
    pub version: u32,
    pub size: usize,
    /// [`Signal::PRIVATE`].
    pub private: bool,
    /// [`Signal::OWN`].
    pub own: bool,
    pub(crate) type_id: TypeId,
    pub(crate) parties: fn(&[u8]) -> [EntityId; 2],
    pub(crate) json: fn(&[u8]) -> serde_json::Value,
}

impl SignalInfo {
    pub(crate) fn of<T: Signal>() -> SignalInfo {
        SignalInfo {
            name: T::NAME,
            version: T::VERSION,
            size: size_of::<T>(),
            private: T::PRIVATE,
            own: T::OWN,
            type_id: TypeId::of::<T>(),
            parties: |bytes| bytemuck::pod_read_unaligned::<T>(bytes).parties(),
            json: |bytes| serde_json::to_value(bytemuck::pod_read_unaligned::<T>(bytes)).unwrap_or(serde_json::Value::Null),
        }
    }

    /// The parties of a signal of this kind held as `bytes` ([`Signal::parties`]).
    pub fn parties(&self, bytes: &[u8]) -> [EntityId; 2] {
        (self.parties)(bytes)
    }

    /// A signal of this kind held as `bytes`, as JSON.
    pub fn json(&self, bytes: &[u8]) -> serde_json::Value {
        (self.json)(bytes)
    }
}

/// What tells one signal from every other, wherever its tick is stepped: the tick it was emitted
/// in, its kind (an index into the schema's signals), its parties, and how many signals of its
/// kind about the same parties were emitted before it in that tick.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct SignalKey {
    pub tick: u64,
    pub kind: u16,
    pub parties: [EntityId; 2],
    pub ordinal: u16,
}

impl SignalKey {
    /// A number made of the whole key, the same wherever it is made: what presentation seeds the
    /// dice of what it draws for one signal with.
    pub fn seed(&self) -> u64 {
        let mut hash = integra_math::hash::Fnv64::new();
        hash.write(&self.tick.to_le_bytes());
        hash.write(&self.kind.to_le_bytes());
        hash.write(&self.parties[0].0.to_le_bytes());
        hash.write(&self.parties[1].0.to_le_bytes());
        hash.write(&(if crate::fault!("kernel.signal_seed_ignores_ordinal") { 0 } else { self.ordinal }).to_le_bytes());
        hash.finish()
    }
}

/// One signal as a [`Signals`] holds it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Record {
    kind: u16,
    ordinal: u16,
    parties: [EntityId; 2],
    start: u32,
    end: u32,
}

/// The signals of one tick, in the order they were emitted.
#[derive(Default, PartialEq, Eq, Debug)]
pub struct Signals {
    tick: u64,
    records: Vec<Record>,
    bytes: Vec<u8>,
}

impl Clone for Signals {
    fn clone(&self) -> Self {
        Signals { tick: self.tick, records: self.records.clone(), bytes: self.bytes.clone() }
    }

    /// A copy into the storage already here.
    fn clone_from(&mut self, source: &Self) {
        self.tick = source.tick;
        self.records.clone_from(&source.records);
        self.bytes.clone_from(&source.bytes);
    }
}

/// One signal of a [`Signals`]: its key and its value's bytes.
#[derive(Clone, Copy, Debug)]
pub struct SignalRef<'a> {
    pub key: SignalKey,
    pub bytes: &'a [u8],
}

impl SignalRef<'_> {
    /// Its value, if it is of kind `T` in `schema`.
    pub fn get<T: Signal>(&self, schema: &Schema) -> Option<T> {
        (self.key.kind as usize == schema.signal_index::<T>()).then(|| bytemuck::pod_read_unaligned(self.bytes))
    }
}

/// Why signal bytes could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalError(pub String);

impl std::fmt::Display for SignalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "bad signals: {}", self.0)
    }
}

impl std::error::Error for SignalError {}

impl Signals {
    /// None yet, of `tick`.
    pub fn new(tick: u64) -> Signals {
        Signals { tick, records: Vec::new(), bytes: Vec::new() }
    }

    /// The tick they were emitted in (the tick of the input that stepped the world).
    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Start over, for `tick`.
    pub(crate) fn begin(&mut self, tick: u64) {
        self.tick = tick;
        self.records.clear();
        self.bytes.clear();
    }

    /// Add one, of `kind`, about `parties`: numbered after those of its kind about the same
    /// parties already here.
    pub(crate) fn push(&mut self, kind: u16, parties: [EntityId; 2], bytes: &[u8]) {
        let ordinal = self.records.iter().filter(|r| r.kind == kind && r.parties == parties).count();
        let ordinal = u16::try_from(ordinal).expect("fewer than 65536 signals of one kind about the same parties a tick");
        let start = self.bytes.len() as u32;
        self.bytes.extend_from_slice(bytes);
        self.records.push(Record { kind, ordinal, parties, start, end: self.bytes.len() as u32 });
    }

    /// Every one, in the order emitted.
    pub fn iter(&self) -> impl Iterator<Item = SignalRef<'_>> + '_ {
        self.records.iter().map(|r| SignalRef {
            key: SignalKey { tick: self.tick, kind: r.kind, parties: r.parties, ordinal: r.ordinal },
            bytes: &self.bytes[r.start as usize..r.end as usize],
        })
    }

    /// The values of kind `T` (registered in `schema`), in the order emitted.
    pub fn of<'a, T: Signal>(&'a self, schema: &Schema) -> impl Iterator<Item = T> + 'a {
        let kind = schema.signal_index::<T>() as u16;
        self.records
            .iter()
            .filter(move |r| r.kind == kind)
            .map(|r| bytemuck::pod_read_unaligned(&self.bytes[r.start as usize..r.end as usize]))
    }

    /// Change each value of kind `T` (`kind`) in place. Its parties must stay what they were.
    pub(crate) fn edit<T: Signal>(&mut self, kind: u16, mut edit: impl FnMut(&mut T)) {
        for r in self.records.iter().filter(|r| r.kind == kind) {
            let bytes = &mut self.bytes[r.start as usize..r.end as usize];
            let mut value: T = bytemuck::pod_read_unaligned(bytes);
            edit(&mut value);
            assert_eq!(value.parties(), r.parties, "a signal's parties are its key: `{}` cannot change them", T::NAME);
            bytes.copy_from_slice(bytemuck::bytes_of(&value));
        }
    }

    /// Only those `keep` says.
    pub fn filtered(&self, mut keep: impl FnMut(&SignalRef<'_>) -> bool) -> Signals {
        let mut out = Signals::new(self.tick);
        for s in self.iter() {
            if keep(&s) {
                let start = out.bytes.len() as u32;
                out.bytes.extend_from_slice(s.bytes);
                let key = s.key;
                out.records.push(Record {
                    kind: key.kind,
                    ordinal: if crate::fault!("kernel.filtered_signals_restart_ordinals") { 0 } else { key.ordinal },
                    parties: key.parties,
                    start,
                    end: out.bytes.len() as u32,
                });
            }
        }
        out
    }

    /// Without the private ones ([`Signal::PRIVATE`]): what may leave the driver, for a client or
    /// a screening. These themselves when none is.
    pub fn without_private(&self, schema: &Schema) -> Signals {
        let signals = schema.signals();
        if self.records.iter().all(|r| !signals[r.kind as usize].private) {
            return self.clone();
        }
        self.filtered(|s| !signals[s.key.kind as usize].private)
    }

    /// Of the signals that are one client's alone ([`Signal::OWN`]), only those of the client
    /// playing `avatar` (none: of nobody's), and of the others every one: what a driver sends a
    /// client, after the game's view.
    pub fn own_to(self, schema: &Schema, avatar: Option<EntityId>) -> Signals {
        let signals = schema.signals();
        if self.records.iter().all(|r| !signals[r.kind as usize].own) {
            return self;
        }
        self.filtered(|s| !signals[s.key.kind as usize].own || avatar == Some(s.key.parties[0]))
    }

    /// These, each value of kind `T` (registered in `schema`) changed by `edit`: what a view tells
    /// one viewer otherwise ([`ReplicationView::signals`](crate::ReplicationView::signals)). Its
    /// parties must stay what they were.
    pub fn edited<T: Signal>(mut self, schema: &Schema, edit: impl FnMut(&mut T)) -> Signals {
        self.edit(schema.signal_index::<T>() as u16, edit);
        self
    }

    /// Append these to `out` as bytes: the tick, how many, then each one's kind, ordinal and
    /// value. Batches appended one after another are read back by [`Signals::decode`].
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.tick.to_le_bytes());
        out.extend_from_slice(&(self.records.len() as u32).to_le_bytes());
        for s in self.iter() {
            out.extend_from_slice(&s.key.kind.to_le_bytes());
            out.extend_from_slice(&s.key.ordinal.to_le_bytes());
            out.extend_from_slice(s.bytes);
        }
    }

    /// Every batch [`Signals::encode`] appended to `bytes`, in order, as `schema` reads them.
    pub fn decode(schema: &Schema, mut bytes: &[u8]) -> Result<Vec<Signals>, SignalError> {
        fn take<'a>(bytes: &mut &'a [u8], n: usize) -> Result<&'a [u8], SignalError> {
            if bytes.len() < n {
                return Err(SignalError("truncated".into()));
            }
            let (head, rest) = bytes.split_at(n);
            *bytes = rest;
            Ok(head)
        }
        let mut batches = Vec::new();
        while !bytes.is_empty() {
            let tick = u64::from_le_bytes(take(&mut bytes, 8)?.try_into().expect("8 bytes"));
            let count = u32::from_le_bytes(take(&mut bytes, 4)?.try_into().expect("4 bytes"));
            let mut batch = Signals::new(tick);
            for _ in 0..count {
                let kind = u16::from_le_bytes(take(&mut bytes, 2)?.try_into().expect("2 bytes"));
                let ordinal = u16::from_le_bytes(take(&mut bytes, 2)?.try_into().expect("2 bytes"));
                let info =
                    schema.signals().get(kind as usize).ok_or_else(|| SignalError(format!("no signal kind {kind}")))?;
                let value = take(&mut bytes, info.size)?;
                let start = batch.bytes.len() as u32;
                batch.bytes.extend_from_slice(value);
                let parties = info.parties(value);
                batch.records.push(Record { kind, ordinal, parties, start, end: batch.bytes.len() as u32 });
            }
            batches.push(batch);
        }
        Ok(batches)
    }

    /// Every one as JSON (`{"kind", "parties", "ordinal", "value"}`), for tools and agents.
    pub fn json(&self, schema: &Schema) -> serde_json::Value {
        serde_json::Value::Array(
            self.iter()
                .map(|s| {
                    let info = &schema.signals()[s.key.kind as usize];
                    serde_json::json!({
                        "kind": info.name,
                        "parties": s.key.parties,
                        "ordinal": s.key.ordinal,
                        "value": info.json(s.bytes),
                    })
                })
                .collect(),
        )
    }
}
