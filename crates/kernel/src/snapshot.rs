//! Snapshots: the canonical byte form of a world.
//!
//! The same bytes serve every purpose: a checkpoint on disk, the state a server sends a client,
//! the starting point of a fork, and (hashed section by section: [`StateHash`]) the fingerprint
//! used to detect divergence.
//!
//! Layout (little-endian):
//!
//! ```text
//! "INTG" format:u32 schema_fingerprint:u64 partition:u16 tick:u64 next_sequence:u64
//! entity_count:u32 entity_id:u64*
//! column_count:u32 { name_len:u16 name version:u32 value_size:u32 count:u32 id:u64* values }*
//! ```
//!
//! **Work follows change.** Each column (and the list of entities) carries a stamp (see
//! `column::Stamp`, read with [`World::column_stamp`]): equal stamps, equal contents, and every
//! change replaces it. These paths use them to cost what changed rather than what exists, each
//! giving exactly the bytes (or the hash) of its full path:
//!
//! - [`World::state_hash`]: a digest per column and one of the list of entities, each kept with
//!   the stamp it was taken at, and one hash over them; equal to [`Snapshot::hash`] of the
//!   world's snapshot, which digests every section of the bytes (see [`StateHash`]);
//! - [`World::cached_snapshot`]: a filtered snapshot (a client's view) that copies, from a
//!   [`ViewCache`] kept per viewer (or one several viewers share: [`World::shared_snapshot`]),
//!   each column whose stamp, filter key and hidden entities are those it was made with, and
//!   filters only the others;
//! - [`World::restore`] in place: a column already holding the snapshot's rows is left alone (its
//!   stamp too), one with the same ids has only its values overwritten;
//! - [`Sections`]: a snapshot kept as pieces shared with the last one wherever the stamp is the
//!   same, and [`World::holds`] (or [`World::differences`]) comparing a world with them by
//!   looking only where stamps differ;
//! - a world's `clone_from` (`Clone::clone_from`): a copy into a world's own storage, touching
//!   only the columns whose stamps are not the source's: a client's prediction rebuilt from its
//!   confirmed world, a timeline's spare storage filled with a state it holds.
//!
//! [`Sections::untracked`] checks the stamps against the bytes, for tests.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use xxhash_rust::xxh3::{Xxh3, xxh3_64, xxh3_128};

use crate::ComponentInfo;
use crate::column::{AnyColumn, Entities, Rows};
use crate::id::EntityId;
use crate::world::World;

/// A read-only projection of canonical storage. Returning alternate bytes allows a game to
/// redact a component without copying the whole world. Component sizes must stay unchanged.
///
/// A filter that also says what it depends on ([`SnapshotFilter::hidden`] and
/// [`SnapshotFilter::component_key`]) can be snapshotted through a [`ViewCache`], which keeps
/// each column's filtered bytes and recomputes only the columns that changed or that the filter
/// now treats differently ([`World::cached_snapshot`]).
pub trait SnapshotFilter {
    fn entity(&self, id: EntityId) -> bool;
    fn component<'a>(&'a self, info: &ComponentInfo, id: EntityId, bytes: &'a [u8]) -> Option<&'a [u8]>;
    /// True if component values in this column are retained byte-for-byte. Entity filtering
    /// still applies: a hidden entity can never survive through an unchanged component column.
    fn unchanged_column(&self, _info: &ComponentInfo) -> bool {
        false
    }
    /// Every entity [`entity`](SnapshotFilter::entity) refuses, ascending, and none other; `None`
    /// (the default) if the filter cannot list them, and then a [`ViewCache`] keeps nothing.
    fn hidden(&self) -> Option<&[EntityId]> {
        None
    }
    /// Everything [`component`](SnapshotFilter::component) does with `info`'s column depends on
    /// besides a row's id and bytes, written to `key` (empty on entry): two filters that write
    /// the same key give a row of the column the same answer. A [`ViewCache`] keeps a column's
    /// bytes only while its contents, this key and which of its entities are hidden stay the
    /// same, so a key that leaves something out sends stale bytes: put in all of it.
    fn component_key(&self, _info: &ComponentInfo, _key: &mut Vec<u8>) {}
}

/// What a [`World::cached_snapshot`] kept of the last snapshot one filter (one client's view)
/// made: the hidden entities, and each column's bytes with the column's stamp and the filter's
/// key for it. Not state, and nothing in it ever reaches the bytes but what a fresh
/// [`World::filtered_snapshot`] with the same filter would write.
///
/// One can also be kept for several filters at once ([`World::view_sections`]): what the views
/// of a group of clients have in common, filtered once for all of them and lent to each
/// ([`World::shared_snapshot`]).
#[derive(Default)]
pub struct ViewCache {
    fingerprint: u64,
    hidden: Vec<EntityId>,
    /// The filtered entity list, for the stamp of the world's list (0: none kept).
    entities: (u64, Vec<u8>),
    /// Whether the last snapshot took the entity list from a shared cache instead.
    lent: bool,
    columns: Vec<Kept>,
    /// Scratch: a filter's key for the column at hand.
    key: Vec<u8>,
    /// How many columns the last snapshot took from what was kept, and how many it filtered.
    reused: usize,
    filtered: usize,
    /// The token of the filtered entity list as kept (0: none kept).
    entities_token: u64,
    /// The sections of the last snapshot made ([`ViewCache::take_marks`]), and its header (`None`:
    /// nothing was kept of the last one, or the cache was last brought up without making one).
    marks: Vec<SectionMark>,
    marked: Option<[u8; HEADER]>,
}

/// One section of a snapshot a [`ViewCache`] made ([`ViewCache::take_marks`]): where it ends in the
/// snapshot's bytes (it starts where the one before ends: the list of entities after the header,
/// the first column four bytes after that list, each other column after the one before), and which
/// bytes it holds, as a number: two sections with the same token hold the same bytes, whichever
/// snapshots of this process they are in and whichever caches made them. Every token comes from
/// one process-wide counter, taken when a cache writes a section and never handed out again, and
/// a section a snapshot takes from a shared cache ([`World::shared_snapshot`]) has the token that
/// cache wrote it under. The converse does not hold (a section filtered anew takes a new token,
/// whatever came of it, and so does one a view keeps itself after a shared cache lent it, or the
/// other way round), which costs whoever compares them a look at the bytes, never a wrong
/// answer. Tokens are never 0, and are not state, as stamps are not: no snapshot or hash holds
/// one, and a world restored or cloned brings none with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SectionMark {
    pub end: usize,
    pub token: u64,
}

/// The next [`SectionMark::token`] handed out.
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

fn fresh_token() -> u64 {
    NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
}

impl ViewCache {
    /// The sections of `snapshot` if it is the last snapshot [`World::cached_snapshot`] or
    /// [`World::shared_snapshot`] made through this cache, as it returned it: its list of
    /// entities, then each of its columns, in their order. A section the snapshot took from a
    /// shared cache has the token that cache has for it: the same in every view cut through it,
    /// and from one of a client's snapshots to the next for as long as the shared cache does not
    /// write that section again. They are given once: `None` the next time, for any other bytes,
    /// and after a snapshot the cache kept nothing of (a filter that does not list what it hides)
    /// or a use that made none ([`World::view_sections`]), so marks never outlive the snapshot
    /// they are of (a view that makes its next snapshot some other way has none). What a state
    /// encoder goes by to tell which sections of two of a client's snapshots are the same without
    /// reading them, so whoever changes a snapshot's bytes after it was made must not ask for its
    /// marks.
    pub fn take_marks(&mut self, snapshot: &[u8]) -> Option<Vec<SectionMark>> {
        let header = self.marked.take()?;
        let made = self.marks.last().is_some_and(|last| last.end == snapshot.len())
            && snapshot.get(..HEADER) == Some(&header[..]);
        made.then(|| std::mem::take(&mut self.marks))
    }

    /// How many columns the last [`World::cached_snapshot`] copied from a cache (this one or a
    /// shared one), and how many it filtered anew.
    pub fn last(&self) -> (usize, usize) {
        (self.reused, self.filtered)
    }
}

#[derive(Default)]
struct Kept {
    /// 0: nothing kept.
    stamp: u64,
    key: Vec<u8>,
    section: Vec<u8>,
    /// Whether the last snapshot took this column from a shared cache instead (and so kept none
    /// of it here).
    lent: bool,
    /// Which bytes `section` holds ([`SectionMark::token`]): a new one each time it is written
    /// (0: nothing kept).
    token: u64,
}

#[cfg(target_endian = "big")]
compile_error!("integra snapshots copy component bytes as-is and assume a little-endian target");

const MAGIC: &[u8; 4] = b"INTG";
const FORMAT: u32 = 1;

/// A world serialised to canonical bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct Snapshot(Vec<u8>);

impl Snapshot {
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Snapshot(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }

    /// The state hash of the world these bytes hold: [`World::state_hash`] of the world they
    /// were taken from and of any world restored from them, computed from the bytes alone (no
    /// schema, no world). See [`StateHash`] for what it is a hash of.
    ///
    /// Fails on bytes that are not sections laid out as a snapshot's are; what the sections
    /// hold (whose schema, which ids) is not looked at.
    pub fn hash(&self) -> Result<StateHash, SnapshotError> {
        let mut r = Reader { bytes: &self.0, pos: 0 };
        let header = r.take(HEADER)?;
        if &header[..4] != MAGIC {
            return Err(SnapshotError::BadMagic);
        }
        let format = u32::from_le_bytes(header[4..8].try_into().expect("4 bytes"));
        if format != FORMAT {
            return Err(SnapshotError::UnsupportedFormat(format));
        }
        let entities = r.u32()? as usize;
        r.take(entities.checked_mul(8).ok_or(SnapshotError::Truncated)?)?;
        let entities = xxh3_128(&self.0[HEADER..r.pos]);
        let columns = r.u32()?;
        let mut hash = Hashed::new(header, entities, columns);
        for _ in 0..columns {
            let start = r.pos;
            let name_len = r.u16()? as usize;
            r.take(name_len + 4)?; // name, version
            let value_size = r.u32()? as usize;
            let count = r.u32()? as usize;
            r.take(count.checked_mul(8).ok_or(SnapshotError::Truncated)?)?;
            r.take(count.checked_mul(value_size).ok_or(SnapshotError::Truncated)?)?;
            hash.column(xxh3_128(&self.0[start..r.pos]));
        }
        if r.pos != self.0.len() {
            return Err(SnapshotError::Corrupt(format!("{} trailing bytes", self.0.len() - r.pos)));
        }
        Ok(hash.finish())
    }
}

impl Snapshot {
    /// A look into snapshot bytes without restoring a world: their tick, and every value of one
    /// component with its entity, ascending. Cheap (it skips every other column), so a client can
    /// read one kind of thing from every state it is sent, even those it never restores.
    ///
    /// Needs no schema: the column is found by `C`'s name, and refused if its version or value
    /// size is not `C`'s. A snapshot without that column holds none of it.
    pub fn peek<C: crate::Component>(bytes: &[u8]) -> Result<(u64, Vec<(EntityId, C)>), SnapshotError> {
        let mut r = Reader { bytes, pos: 0 };
        if r.take(4)? != MAGIC {
            return Err(SnapshotError::BadMagic);
        }
        let format = r.u32()?;
        if format != FORMAT {
            return Err(SnapshotError::UnsupportedFormat(format));
        }
        r.take(8 + 2)?; // schema fingerprint, partition
        let tick = r.u64()?;
        r.take(8)?; // next sequence
        let entities = r.u32()? as usize;
        r.take(entities.checked_mul(8).ok_or(SnapshotError::Truncated)?)?;
        let size = std::mem::size_of::<C>();
        for _ in 0..r.u32()? {
            let name_len = r.u16()? as usize;
            let name = r.take(name_len)?;
            let (version, value_size) = (r.u32()?, r.u32()? as usize);
            let count = r.u32()? as usize;
            let ids = r.take(count.checked_mul(8).ok_or(SnapshotError::Truncated)?)?;
            let values = r.take(count.checked_mul(value_size).ok_or(SnapshotError::Truncated)?)?;
            if name != C::NAME.as_bytes() {
                continue;
            }
            if version != C::VERSION || value_size != size {
                return Err(SnapshotError::Corrupt(format!(
                    "`{}` is v{version} ({value_size} bytes), not v{} ({size} bytes)",
                    C::NAME,
                    C::VERSION
                )));
            }
            let found = ids
                .as_chunks::<8>()
                .0
                .iter()
                .zip(values.chunks_exact(size))
                .map(|(id, value)| (EntityId(u64::from_le_bytes(*id)), bytemuck::pod_read_unaligned(value)))
                .collect();
            return Ok((tick, found));
        }
        Ok((tick, Vec::new()))
    }
}

impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.hash() {
            Ok(hash) => write!(f, "Snapshot({} bytes, {hash})", self.0.len()),
            Err(error) => write!(f, "Snapshot({} bytes, {error})", self.0.len()),
        }
    }
}

/// The fingerprint of a world's state: equal for equal snapshot bytes, and (as far as 64 bits
/// tell) only for them. Shown and serialised as 16 hex digits (a JSON number would lose
/// precision in JavaScript).
///
/// A snapshot is a header and then sections, the list of entities and one per column (see the
/// module's layout). The hash is taken in two levels, so that a world can keep the part of it
/// that has not changed:
///
/// ```text
/// digest(section) = XXH3-128 of the section's bytes, exactly as the snapshot holds them
///                   (entities: count, ids; a column: name_len, name, version, value_size,
///                   count, ids, values)
/// state hash      = XXH3-64 of  header (34 bytes: magic to next_sequence)
///                               digest(entities)            16 bytes, little-endian
///                               column_count:u32
///                               digest(column)*             16 bytes each, in schema order
/// ```
///
/// One definition, two routes to it: [`Snapshot::hash`] from bytes, digesting every section, and
/// [`World::state_hash`] from a live world, which keeps each section's digest with the stamp of
/// the contents it was taken of and digests again only what changed since.
///
/// The digests are 128 bits wide so that the 64-bit result is as good a fingerprint as a hash of
/// the bytes whole: two states collide only if the final 64 bits do, or two different sections
/// share 128. Every digest has its own fixed place under a count, so no two layouts of sections
/// give the same input to the final hash.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct StateHash(pub u64);

impl fmt::Display for StateHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

impl fmt::Debug for StateHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl Serialize for StateHash {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for StateHash {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        u64::from_str_radix(&text, 16).map(StateHash).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotError {
    BadMagic,
    UnsupportedFormat(u32),
    /// The snapshot was written by a build with a different component schema.
    SchemaMismatch {
        expected: u64,
        found: u64,
    },
    Truncated,
    Corrupt(String),
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SnapshotError::BadMagic => write!(f, "not an integra snapshot"),
            SnapshotError::UnsupportedFormat(v) => write!(f, "unsupported snapshot format {v}"),
            SnapshotError::SchemaMismatch { expected, found } => {
                write!(f, "schema mismatch: this build is {expected:016x}, the snapshot is {found:016x}")
            }
            SnapshotError::Truncated => write!(f, "snapshot is truncated"),
            SnapshotError::Corrupt(why) => write!(f, "snapshot is corrupt: {why}"),
        }
    }
}

impl std::error::Error for SnapshotError {}

/// A world's snapshot kept in pieces: the header, the list of entities and one piece per column,
/// each piece with the [stamp](World::column_stamp) of what it was made from. Made by
/// [`World::sections`], which shares every piece whose source has not changed with the sections
/// made before, so keeping a world's snapshot tick after tick costs the columns that changed;
/// compared with a world by [`World::holds`], which needs to look only at the columns whose stamp
/// is not the piece's. The bytes are exactly [`World::snapshot`]'s ([`Sections::to_snapshot`]).
#[derive(Clone)]
pub struct Sections {
    header: [u8; HEADER],
    entities: Piece,
    columns: Vec<Piece>,
}

#[derive(Clone)]
struct Piece {
    stamp: u64,
    /// The bytes of every piece one [`World::sections`] encoded, in one allocation...
    page: Arc<Vec<u8>>,
    /// ...and where this one's are in it.
    at: std::ops::Range<usize>,
}

impl Piece {
    fn bytes(&self) -> &[u8] {
        &self.page[self.at.clone()]
    }
}

impl Sections {
    /// What in `world` has the stamp a piece of these sections was made with but not its bytes:
    /// a change that did not replace the stamp, which would make a cached view or a kept
    /// prediction wrong. Names the columns (and `"entities"` for the list of entities); empty
    /// when every stamp told the truth. For tests: take sections of a world, change it (a tick,
    /// a restore), and ask.
    pub fn untracked(&self, world: &World) -> Vec<&'static str> {
        let mut wrong = Vec::new();
        let differs = |piece: &Piece, stamp: u64, encode: &dyn Fn(&mut Compare<'_>)| {
            let mut compare = Compare { rest: piece.bytes(), equal: true };
            encode(&mut compare);
            piece.stamp == stamp && !compare.matched()
        };
        if differs(&self.entities, world.entities.stamp(), &|out| put_ids(world.entities.rows(), out)) {
            wrong.push("entities");
        }
        for ((info, column), piece) in world.schema.components().iter().zip(&world.columns).zip(&self.columns) {
            if differs(piece, column.stamp(), &|out| put_column(info, &**column, out)) {
                wrong.push(info.name);
            }
        }
        wrong
    }

    pub fn to_snapshot(&self) -> Snapshot {
        let len = HEADER + self.entities.at.len() + 4 + self.columns.iter().map(|c| c.at.len()).sum::<usize>();
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(&self.header);
        out.extend_from_slice(self.entities.bytes());
        out.extend_from_slice(&(self.columns.len() as u32).to_le_bytes());
        for column in &self.columns {
            out.extend_from_slice(column.bytes());
        }
        Snapshot(out)
    }
}

/// What some entities of a world hold ([`World::subset`]): equal subsets mean equal state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subset(Vec<u8>);

impl Subset {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A [`Sink`] that compares what is put with bytes instead of keeping it: whether the encoding
/// would be exactly `rest`.
struct Compare<'a> {
    rest: &'a [u8],
    equal: bool,
}

impl Sink for Compare<'_> {
    fn put(&mut self, bytes: &[u8]) {
        if self.equal && self.rest.starts_with(bytes) {
            self.rest = &self.rest[bytes.len()..];
        } else {
            self.equal = false;
        }
    }
}

impl Compare<'_> {
    fn matched(&self) -> bool {
        self.equal && self.rest.is_empty()
    }
}

// ---- encoding -------------------------------------------------------------------------------

/// A section's digest being taken as the section is encoded: XXH3 streamed, which equals XXH3
/// of the section's bytes whole (what [`Snapshot::hash`] takes).
struct Digest(Xxh3);

/// Where encoded bytes go: a buffer for snapshots, a hasher for a section's digest. One encoder
/// for both guarantees that a world and its snapshot digest the same bytes.
trait Sink {
    fn put(&mut self, bytes: &[u8]);
}

impl Sink for Vec<u8> {
    fn put(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

impl Sink for Digest {
    fn put(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }
}

fn encode(world: &World, out: &mut impl Sink) {
    out.put(MAGIC);
    out.put(&FORMAT.to_le_bytes());
    out.put(&world.schema.fingerprint().to_le_bytes());
    out.put(&world.partition.to_le_bytes());
    out.put(&world.tick.to_le_bytes());
    out.put(&world.next_sequence.to_le_bytes());
    put_ids(world.entities.rows(), out);
    out.put(&(world.columns.len() as u32).to_le_bytes());
    for (info, column) in world.schema.components().iter().zip(&world.columns) {
        put_column(info, &**column, out);
    }
}

/// The 34 bytes every snapshot of `world` starts with (magic to the id counter).
fn header(world: &World) -> [u8; HEADER] {
    let mut out = [0; HEADER];
    let parts: [&[u8]; 6] = [
        MAGIC,
        &FORMAT.to_le_bytes(),
        &world.schema.fingerprint().to_le_bytes(),
        &world.partition.to_le_bytes(),
        &world.tick.to_le_bytes(),
        &world.next_sequence.to_le_bytes(),
    ];
    let mut at = 0;
    for part in parts {
        out[at..at + part.len()].copy_from_slice(part);
        at += part.len();
    }
    out
}

const HEADER: usize = 34;
/// Where the id counter starts in the header (it ends it).
const SEQUENCE_AT: usize = HEADER - 8;

/// What names a column in a snapshot: its name, version and value size.
fn put_column_name(info: &ComponentInfo, out: &mut impl Sink) {
    out.put(&(info.name.len() as u16).to_le_bytes());
    out.put(info.name.as_bytes());
    out.put(&info.version.to_le_bytes());
    out.put(&(info.size as u32).to_le_bytes());
}

/// One column as a snapshot holds it: its name, then its rows' ids, then their values.
fn put_column(info: &ComponentInfo, column: &dyn AnyColumn, out: &mut impl Sink) {
    put_column_name(info, out);
    let rows = column.rows();
    put_ids(rows, out);
    if !rows.dirty() {
        out.put(column.bytes());
    } else {
        for (row, value) in column.bytes().chunks_exact(info.size).enumerate() {
            if !rows.is_gone(row) {
                out.put(value);
            }
        }
    }
}

/// One column of a filtered snapshot ([`World::filtered_snapshot`]); `rows` is scratch.
fn put_filtered_column<'a>(
    info: &ComponentInfo,
    column: &'a dyn AnyColumn,
    filter: &'a impl SnapshotFilter,
    rows: &mut Vec<(EntityId, &'a [u8])>,
    out: &mut Vec<u8>,
) {
    put_column_name(info, out);
    let ids = column.rows();
    if !ids.dirty() && filter.unchanged_column(info) && ids.ids.iter().all(|&id| filter.entity(id)) {
        out.extend_from_slice(&(ids.ids.len() as u32).to_le_bytes());
        out.extend_from_slice(bytemuck::cast_slice(&ids.ids));
        out.extend_from_slice(column.bytes());
        return;
    }
    // Evaluate the projection once per row. Canonical storage writes all ids before all values.
    rows.clear();
    for (i, &id) in ids.ids.iter().enumerate() {
        if !ids.is_gone(i) && filter.entity(id) {
            let bytes = &column.bytes()[i * info.size..(i + 1) * info.size];
            if let Some(bytes) = filter.component(info, id, bytes) {
                assert_eq!(bytes.len(), info.size, "filtered component size");
                rows.push((id, bytes));
            }
        }
    }
    out.extend_from_slice(&(rows.len() as u32).to_le_bytes());
    for (id, _) in rows.iter() {
        out.extend_from_slice(&id.0.to_le_bytes());
    }
    for (_, bytes) in rows.iter() {
        out.extend_from_slice(bytes);
    }
}

/// Where a world is not a snapshot's sections ([`World::differences`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Differences {
    /// The tick (or the partition, or the schema).
    pub tick: bool,
    /// The id counter: one world handed out ids the other did not.
    pub sequence: bool,
    /// Entities in one list of entities and not the other, ascending.
    pub entities: Vec<EntityId>,
    /// Each column that differs, in schema order, with the entities whose rows differ there
    /// (in one and not the other, or other bytes), ascending.
    pub columns: Vec<(&'static str, Vec<EntityId>)>,
}

impl Differences {
    pub fn is_empty(&self) -> bool {
        !self.tick && !self.sequence && self.entities.is_empty() && self.columns.is_empty()
    }
}

/// The ids of a list of entities as a snapshot holds it (a count, then the ids).
fn ids_of(bytes: &[u8]) -> Vec<EntityId> {
    bytes.get(4..).unwrap_or_default().as_chunks::<8>().0.iter().map(|id| EntityId(u64::from_le_bytes(*id))).collect()
}

/// The ids whose rows differ between two encodings of one column (`put_column`), whose rows
/// start `at` bytes in (after the name, version and size) and hold `size` bytes each.
fn differing_rows(a: &[u8], b: &[u8], at: usize, size: usize) -> Vec<EntityId> {
    fn rows(bytes: &[u8], at: usize) -> Option<(Vec<EntityId>, &[u8])> {
        let count = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
        let ids = ids_of(bytes.get(at..at + 4 + count * 8)?);
        Some((ids, bytes.get(at + 4 + count * 8..)?))
    }
    let (Some((ids_a, values_a)), Some((ids_b, values_b))) = (rows(a, at), rows(b, at)) else { return Vec::new() };
    fn value(values: &[u8], i: usize, size: usize) -> &[u8] {
        values.get(i * size..(i + 1) * size).unwrap_or_default()
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < ids_a.len() || j < ids_b.len() {
        match (ids_a.get(i), ids_b.get(j)) {
            (Some(x), Some(y)) if x == y => {
                if value(values_a, i, size) != value(values_b, j, size) {
                    out.push(*x);
                }
                i += 1;
                j += 1;
            }
            (Some(x), Some(y)) if x < y => {
                out.push(*x);
                i += 1;
            }
            (Some(x), None) => {
                out.push(*x);
                i += 1;
            }
            (_, Some(y)) => {
                out.push(*y);
                j += 1;
            }
            (None, None) => unreachable!("the loop ends first"),
        }
    }
    out
}

/// The ids in exactly one of two ascending lists, ascending.
fn either_not_both(a: &[EntityId], b: &[EntityId]) -> Vec<EntityId> {
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() || j < b.len() {
        match (a.get(i), b.get(j)) {
            (Some(x), Some(y)) if x == y => {
                i += 1;
                j += 1;
            }
            (Some(x), Some(y)) if x < y => {
                out.push(*x);
                i += 1;
            }
            (Some(x), None) => {
                out.push(*x);
                i += 1;
            }
            (_, Some(y)) => {
                out.push(*y);
                j += 1;
            }
            (None, None) => unreachable!("the loop ends first"),
        }
    }
    out
}

/// A state hash being put together from its parts, in order: see [`StateHash`].
struct Hashed(Vec<u8>);

impl Hashed {
    /// `header` is the snapshot's (`HEADER` bytes), `entities` the digest of its list of
    /// entities; a digest per column follows ([`Hashed::column`]).
    fn new(header: &[u8], entities: u128, columns: u32) -> Hashed {
        let mut parts = Vec::with_capacity(HEADER + 16 + 4 + columns as usize * 16);
        parts.extend_from_slice(header);
        parts.extend_from_slice(&entities.to_le_bytes());
        parts.extend_from_slice(&columns.to_le_bytes());
        Hashed(parts)
    }

    fn column(&mut self, digest: u128) {
        self.0.extend_from_slice(&digest.to_le_bytes());
    }

    fn finish(self) -> StateHash {
        StateHash(xxh3_64(&self.0))
    }
}

/// A section of at least this many bytes is digested as it is encoded ([`Digest`]); a smaller
/// one is encoded into a buffer and digested from there, which costs a copy of it and saves the
/// streaming hasher's setup and its bookkeeping per piece: the larger cost for a small section,
/// and most sections are small.
const STREAMED: usize = 4096;

/// The digest of the section [`put_ids`] writes for `rows`; `section` is scratch.
fn ids_digest(rows: &Rows, section: &mut Vec<u8>) -> u128 {
    if !rows.dirty() && rows.len() * 8 >= STREAMED {
        let mut digest = Digest(Xxh3::new());
        put_ids(rows, &mut digest);
        return digest.0.digest128();
    }
    section.clear();
    put_ids(rows, section);
    xxh3_128(section)
}

/// The digest of the section [`put_column`] writes for `column`; `section` is scratch.
fn column_digest(info: &ComponentInfo, column: &dyn AnyColumn, section: &mut Vec<u8>) -> u128 {
    let rows = column.rows();
    // Rows that are gone are skipped one value at a time: gathered first, whatever the size.
    if !rows.dirty() && rows.len() * (8 + info.size) >= STREAMED {
        let mut digest = Digest(Xxh3::new());
        put_column(info, column, &mut digest);
        return if crate::fault!("kernel.big_column_64bit") { digest.0.digest().into() } else { digest.0.digest128() };
    }
    section.clear();
    put_column(info, column, section);
    xxh3_128(section)
}

/// A count, then the ids of the rows that are not gone (little-endian `u64`s: on the
/// little-endian targets snapshots require, the ids' own bytes).
fn put_ids(rows: &Rows, out: &mut impl Sink) {
    out.put(&(rows.len() as u32).to_le_bytes());
    if !rows.dirty() {
        out.put(bytemuck::cast_slice(&rows.ids));
    } else {
        for id in rows.alive() {
            out.put(&id.0.to_le_bytes());
        }
    }
}

impl World {
    pub fn filtered_snapshot(&self, filter: &impl SnapshotFilter) -> Snapshot {
        let mut out = Vec::with_capacity(4096);
        out.extend_from_slice(&header(self));
        self.put_filtered_entities(filter, &mut out);
        out.extend_from_slice(&(self.columns.len() as u32).to_le_bytes());
        let mut rows = Vec::new();
        for (info, column) in self.schema.components().iter().zip(&self.columns) {
            put_filtered_column(info, &**column, filter, &mut rows, &mut out);
        }
        Snapshot(out)
    }

    fn put_filtered_entities(&self, filter: &impl SnapshotFilter, out: &mut Vec<u8>) {
        let count = self.entities.iter().filter(|&id| filter.entity(id)).count();
        out.extend_from_slice(&(count as u32).to_le_bytes());
        for id in self.entities.iter() {
            if filter.entity(id) {
                out.extend_from_slice(&id.0.to_le_bytes());
            }
        }
    }

    /// [`World::filtered_snapshot`], the same bytes, made with what `cache` kept from the last
    /// snapshot it made with a filter like `filter` (the same client's view, a few ticks ago):
    /// a column whose contents have not changed since (its stamp), for which the filter writes
    /// the same [key](SnapshotFilter::component_key) and none of whose entities was hidden then
    /// and is not now or the other way round, is copied from the cache instead of filtered row
    /// by row. What a snapshot costs then follows what changed, not what there is.
    ///
    /// A filter that does not list what it [hides](SnapshotFilter::hidden) is snapshotted in full.
    pub fn cached_snapshot(&self, filter: &impl SnapshotFilter, cache: &mut ViewCache) -> Snapshot {
        self.shared_snapshot(filter, None, cache)
    }

    /// Bring `cache` up to `filter`'s view of the world as it is now without making a snapshot of
    /// it: every column filtered that [`World::cached_snapshot`] would filter. For a cache kept
    /// for several filters at once: what a group of clients' views have in common, filtered once
    /// and then lent to each of them ([`World::shared_snapshot`]) by any one of theirs. A filter
    /// that does not list what it hides leaves `cache` holding nothing.
    pub fn view_sections(&self, filter: &impl SnapshotFilter, cache: &mut ViewCache) {
        match filter.hidden() {
            Some(hidden) => self.refresh(filter, hidden, None, cache),
            None => *cache = ViewCache::default(),
        }
        // No snapshot was made: the marks of the last one made, if any, are let go.
        cache.marked = None;
    }

    /// [`World::cached_snapshot`], the same bytes, taking from `shared` (a cache another filter
    /// brought up to this world: [`World::view_sections`]) every column it holds as this filter
    /// would make it: the two hide the same entities, the column is as it was when `shared` kept
    /// it (its stamp), and both filters write the same [key](SnapshotFilter::component_key) for
    /// it, which is all a column's filtered bytes depend on. Those columns are neither filtered
    /// nor kept in `cache`; the others (what this filter alone is shown: its key differs) are, as
    /// ever. So the clients of one group cost one filtering of what they share, and each its own
    /// of the little that is its alone. A `shared` that fits nowhere changes nothing.
    ///
    /// The snapshot's marks ([`ViewCache::take_marks`]) are `cache`'s to give, as ever: a section
    /// taken from `shared` is marked with the token `shared` has for it.
    pub fn shared_snapshot(
        &self,
        filter: &impl SnapshotFilter,
        shared: Option<&ViewCache>,
        cache: &mut ViewCache,
    ) -> Snapshot {
        let Some(hidden) = filter.hidden() else {
            cache.marked = None;
            return self.filtered_snapshot(filter);
        };
        self.refresh(filter, hidden, shared, cache);
        // Each section from where it is: the shared cache's where it lends it, with the token it
        // has for it there, and this cache's own otherwise.
        let lender = |lent: bool| shared.filter(|_| lent);
        let (entities, token) = match lender(cache.lent) {
            Some(shared) => (&shared.entities.1, shared.entities_token),
            None => (&cache.entities.1, cache.entities_token),
        };
        let sections = cache.columns.iter().enumerate().map(|(i, kept)| match lender(kept.lent) {
            Some(shared) => &shared.columns[i],
            None => kept,
        });
        // Size the output from the bytes it will actually hold. The entity list alone can exceed
        // 4 KB, and changed columns can grow since the previous view.
        let size = HEADER + entities.len() + 4 + sections.clone().map(|kept| kept.section.len()).sum::<usize>();
        let mut out = Vec::with_capacity(size);
        let header = header(self);
        cache.marked = Some(header);
        out.extend_from_slice(&header);
        out.extend_from_slice(entities);
        cache.marks.clear();
        cache.marks.reserve_exact(1 + cache.columns.len());
        cache.marks.push(SectionMark { end: out.len(), token });
        out.extend_from_slice(&(self.columns.len() as u32).to_le_bytes());
        for kept in sections {
            out.extend_from_slice(&kept.section);
            cache.marks.push(SectionMark { end: out.len(), token: kept.token });
        }
        debug_assert!(cache.marks.iter().all(|mark| mark.token != 0), "a section of a cached view has no token");
        debug_assert_eq!(out, self.filtered_snapshot(filter).0, "a cached view differs from a fresh one");
        Snapshot(out)
    }

    /// Bring `cache` up to `filter`'s view (which hides `hidden`) of the world as it is now:
    /// every column either marked as lent by `shared` or kept, filtered anew (under a new token)
    /// where what was kept no longer holds.
    ///
    /// What is kept holds for the entities the cache last hid (`ViewCache::hidden`), so a column
    /// or the entity list taken from `shared` is dropped here, its token with it: left kept, it
    /// would miss whoever came into or went out of sight while it was not looked at. Kept again
    /// later, it is filtered anew.
    fn refresh(
        &self,
        filter: &impl SnapshotFilter,
        hidden: &[EntityId],
        shared: Option<&ViewCache>,
        cache: &mut ViewCache,
    ) {
        let components = self.schema.components();
        let fingerprint = self.schema.fingerprint();
        if cache.fingerprint != fingerprint || cache.columns.len() != components.len() {
            *cache = ViewCache { fingerprint, ..ViewCache::default() };
            cache.columns.resize_with(components.len(), Kept::default);
        }
        // A shared cache lends only to a filter that hides exactly whom it hid.
        let shared = shared
            .filter(|s| s.fingerprint == fingerprint && s.columns.len() == components.len() && s.hidden == hidden);
        // Who was hidden then and is not now, or the other way round: a column holding any of
        // them is filtered anew.
        let flipped = either_not_both(&cache.hidden, hidden);
        let entities = self.entities.stamp();
        cache.lent = shared.is_some_and(|s| s.entities.0 == entities);
        if cache.lent {
            (cache.entities, cache.entities_token) = ((0, Vec::new()), 0);
        } else if cache.entities.0 != entities || !flipped.is_empty() {
            cache.entities.1.clear();
            self.put_filtered_entities(filter, &mut cache.entities.1);
            cache.entities.0 = entities;
            cache.entities_token = fresh_token();
        }
        let (mut reused, mut filtered) = (0, 0);
        let mut rows = Vec::new();
        for (i, ((info, column), kept)) in components.iter().zip(&self.columns).zip(&mut cache.columns).enumerate() {
            let stamp = column.stamp();
            cache.key.clear();
            filter.component_key(info, &mut cache.key);
            kept.lent = shared.is_some_and(|s| s.columns[i].stamp == stamp && s.columns[i].key == cache.key);
            if kept.lent {
                reused += 1;
                if kept.stamp != 0 {
                    (kept.stamp, kept.token, kept.section) = (0, 0, Vec::new());
                }
                continue;
            }
            let same = kept.stamp == stamp
                && kept.key == cache.key
                && !flipped.iter().any(|&id| column.rows().position(id).is_some());
            if same {
                reused += 1;
            } else {
                filtered += 1;
                kept.section.clear();
                put_filtered_column(info, &**column, filter, &mut rows, &mut kept.section);
                kept.stamp = stamp;
                kept.token = fresh_token();
                std::mem::swap(&mut kept.key, &mut cache.key);
            }
        }
        cache.hidden.clear();
        cache.hidden.extend_from_slice(hidden);
        (cache.reused, cache.filtered) = (reused, filtered);
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut bytes = Vec::with_capacity(4096);
        encode(self, &mut bytes);
        Snapshot(bytes)
    }

    /// This world's snapshot as [`Sections`], taking from `previous` (sections of this world, or
    /// of any world, made earlier) every piece whose source has the same stamp now, and encoding
    /// only the others.
    pub fn sections(&self, previous: Option<&Sections>) -> Sections {
        let previous = previous.filter(|p| p.columns.len() == self.columns.len());
        let components = self.schema.components();
        // What can be shared (`None`: to encode), the list of entities first.
        let stamps: Vec<u64> =
            std::iter::once(self.entities.stamp()).chain(self.columns.iter().map(|c| c.stamp())).collect();
        let shared: Vec<Option<&Piece>> = stamps
            .iter()
            .enumerate()
            .map(|(i, &stamp)| {
                let kept = previous.map(|p| if i == 0 { &p.entities } else { &p.columns[i - 1] });
                kept.filter(|kept| kept.stamp == stamp)
            })
            .collect();
        // The rest, encoded into one page.
        let len = |i: usize| match i {
            0 => 4 + self.entities.len() * 8,
            _ => {
                let info = &components[i - 1];
                2 + info.name.len() + 12 + self.columns[i - 1].rows().len() * (8 + info.size)
            }
        };
        let mut page = Vec::with_capacity((0..stamps.len()).filter(|&i| shared[i].is_none()).map(len).sum());
        let mut at = vec![0..0; stamps.len()];
        for i in (0..stamps.len()).filter(|&i| shared[i].is_none()) {
            let start = page.len();
            match i {
                0 => put_ids(self.entities.rows(), &mut page),
                _ => put_column(&components[i - 1], &*self.columns[i - 1], &mut page),
            }
            at[i] = start..page.len();
        }
        let page = Arc::new(page);
        let mut pieces = stamps.iter().zip(shared).zip(at).map(|((&stamp, shared), at)| match shared {
            Some(kept) => kept.clone(),
            None => Piece { stamp, page: page.clone(), at },
        });
        let entities = pieces.next().expect("the list of entities");
        Sections { header: header(self), entities, columns: pieces.collect() }
    }

    /// Whether this world's snapshot is exactly `sections`' bytes. A piece made from what has
    /// the same stamp here is not looked at: it holds what this world does.
    pub fn holds(&self, sections: &Sections) -> bool {
        if sections.header != header(self) || sections.columns.len() != self.columns.len() {
            return false;
        }
        let same = |piece: &Piece, stamp: u64, encode: &dyn Fn(&mut Compare<'_>)| {
            if piece.stamp == stamp {
                return true;
            }
            let mut compare = Compare { rest: piece.bytes(), equal: true };
            encode(&mut compare);
            compare.matched()
        };
        same(&sections.entities, self.entities.stamp(), &|out| put_ids(self.entities.rows(), out))
            && self
                .schema
                .components()
                .iter()
                .zip(&self.columns)
                .zip(&sections.columns)
                .all(|((info, column), piece)| same(piece, column.stamp(), &|out| put_column(info, &**column, out)))
    }

    /// Where this world's snapshot is not `sections`' bytes ([`World::holds`] says only whether,
    /// stopping at the first difference): whether the tick (or the partition) differs, whether
    /// the id counter does (one spawned what the other did not), the entities in one list of
    /// entities and not the other, and, column by column, the entities whose row is in one and not
    /// the other or holds other bytes. Empty exactly when `holds` is true, so one pass answers
    /// both. Looks, as `holds` does, only where a stamp is not its piece's, and compares a column
    /// as it encodes it, encoding into a buffer only one that differs. What a client reads to
    /// say whether, and why, a state was not its prediction.
    pub fn differences(&self, sections: &Sections) -> Differences {
        let mine = header(self);
        let mut differences = Differences {
            tick: sections.header[..SEQUENCE_AT] != mine[..SEQUENCE_AT],
            sequence: sections.header[SEQUENCE_AT..] != mine[SEQUENCE_AT..],
            ..Differences::default()
        };
        if sections.entities.stamp != self.entities.stamp() {
            let ids = ids_of(sections.entities.bytes());
            let alive: Vec<EntityId> = self.entities.rows().alive().collect();
            differences.entities = either_not_both(&ids, &alive);
        }
        if sections.columns.len() != self.columns.len() {
            differences.tick = true;
            return differences;
        }
        let mut encoded = Vec::new();
        for ((info, column), piece) in self.schema.components().iter().zip(&self.columns).zip(&sections.columns) {
            if piece.stamp == column.stamp() {
                continue;
            }
            let mut compare = Compare { rest: piece.bytes(), equal: true };
            put_column(info, &**column, &mut compare);
            if compare.matched() {
                continue;
            }
            encoded.clear();
            put_column(info, &**column, &mut encoded);
            let rows = differing_rows(piece.bytes(), &encoded, 2 + info.name.len() + 8, info.size);
            differences.columns.push((info.name, rows));
        }
        differences
    }

    /// Take `from`'s rows of `entities`, every component of them: each row becomes the value
    /// `from` holds, or is removed where `from` has none, and a column whose rows of them are
    /// already `from`'s is not touched (its stamp stays). Nothing else changes: not the tick, the
    /// id counter or the list of entities, so `entities` should be alive in both. `from` is a
    /// world of the same schema: a client takes into its prediction what a state says of what it
    /// does not predict.
    pub fn adopt(&mut self, from: &World, entities: &[EntityId]) {
        assert_eq!(self.schema.fingerprint(), from.schema.fingerprint(), "adopting from a world of another schema");
        for (column, source) in self.columns.iter_mut().zip(&from.columns) {
            column.adopt(&**source, entities);
        }
    }

    /// The canonical bytes of what `entities` (in any order, repeats allowed) hold in this world:
    /// the tick, then for each of them in id order whether it lives and its row of every column
    /// that has one. Two worlds' subsets of the same entities are equal exactly when those
    /// entities hold the same in both (at the same tick), whatever else differs: what a client in
    /// lite prediction compares (`Game::prediction_scope`). Costs a lookup per entity and column.
    pub fn subset(&self, entities: &[EntityId]) -> Subset {
        let mut ids = entities.to_vec();
        ids.sort_unstable();
        ids.dedup();
        let mut out = Vec::with_capacity(16 + ids.len() * 64);
        out.extend_from_slice(&self.tick.to_le_bytes());
        for id in ids {
            out.extend_from_slice(&id.0.to_le_bytes());
            out.push(u8::from(self.entities.contains(id) || crate::fault!("kernel.subset_calls_every_entity_alive")));
            for (index, (info, column)) in self.schema.components().iter().zip(&self.columns).enumerate() {
                if let Some(row) = column.rows().position(id) {
                    out.extend_from_slice(&(index as u32).to_le_bytes());
                    out.extend_from_slice(&column.bytes()[row * info.size..(row + 1) * info.size]);
                }
            }
        }
        Subset(out)
    }

    /// The stamp of the contents of the column at `index` in the schema: a number equal stamps
    /// of which (of any two worlds in this process) mean equal contents, and which every change
    /// to the column (insert, remove, `get_mut`, an `iter_mut` or `join_mut` that met a row, an
    /// `amend`, `put` or `join_amend` that left another value, a resource's `_mut`, a
    /// JSON or document setter, a restore that changes it) replaces with a new one. A copy of
    /// a world keeps the stamps until it changes. Not state: no snapshot or hash holds it (a hash
    /// holds what the contents digest to, whatever their stamp).
    pub fn column_stamp(&self, index: usize) -> u64 {
        self.columns[index].stamp()
    }

    /// What column `index`'s contents digest to: what the state hash holds of it
    /// ([`World::state_hash`], kept with the stamp it was taken at). Two digests of a column are
    /// equal when its bytes in a snapshot are (and, a digest being long, only then): how a tool
    /// tells a column that was written from one that was changed.
    pub fn column_digest(&self, index: usize) -> u128 {
        let (info, column) = (&self.schema.components()[index], &self.columns[index]);
        column.stamped().digest(|| column_digest(info, &**column, &mut Vec::new()))
    }

    /// The stamp of the list of live entities, as [`World::column_stamp`] is of a column's.
    pub fn entities_stamp(&self) -> u64 {
        self.entities.stamp()
    }

    /// The state hash of this world: [`Snapshot::hash`] of [`World::snapshot`], without
    /// building the bytes and without reading what has not changed. See [`StateHash`].
    ///
    /// The digest of each column, and of the list of entities, is kept with the stamp it was
    /// taken at (`column::Stamped`) and taken again only when the stamp is another: a tick that
    /// wrote five columns digests five, and a world nothing wrote to hashes its kept digests. A
    /// copy of a world carries them, so a fork hashes what it changed.
    ///
    /// Callable from any number of threads at once on a shared world: they take the same
    /// digests and keep the same ones.
    pub fn state_hash(&self) -> StateHash {
        let mut section = Vec::new();
        let entities = self.entities.stamped().digest(|| ids_digest(self.entities.rows(), &mut section));
        let mut hash = Hashed::new(&header(self), entities, self.columns.len() as u32);
        for (info, column) in self.schema.components().iter().zip(&self.columns) {
            hash.column(column.stamped().digest(|| column_digest(info, &**column, &mut section)));
        }
        hash.finish()
    }

    /// Replace this world's state with a snapshot's. On error the world is left unchanged.
    ///
    /// In place, and only where it differs: a column that already holds exactly what the
    /// snapshot does is left as it is (its stamp too, so whatever kept it knows it is
    /// unchanged), one whose rows are the same entities has only its values overwritten. The
    /// world is the same as if it had been rebuilt from the bytes; restoring a world from the
    /// next state of the same stream costs what changed, plus a comparison of the rest.
    pub fn restore(&mut self, bytes: &[u8]) -> Result<(), SnapshotError> {
        let parsed = self.parse(bytes)?;
        self.partition = parsed.partition;
        self.tick = parsed.tick.max(self.tick * u64::from(crate::fault!("kernel.restore_keeps_later_tick")));
        // A restored world has emitted nothing: signals are no state.
        self.signals.begin(parsed.tick);
        self.next_sequence = parsed.next_sequence;
        let rows = self.entities.rows();
        if rows.dirty() || bytemuck::cast_slice::<EntityId, [u8; 8]>(&rows.ids) != parsed.entities {
            self.entities.load(parsed.entities.iter().map(|id| EntityId(u64::from_le_bytes(*id))));
        }
        for (column, (ids, values)) in self.columns.iter_mut().zip(parsed.columns) {
            column.update(bytemuck::cast_slice(ids), values);
        }
        Ok(())
    }

    /// Go back to a snapshot of this world (one it took earlier), keeping the world's clock: the
    /// tick stays where it is, so time still only runs forward (inputs, recordings and every
    /// driver count on that), and the id counter never goes back, so no id ever means two things.
    ///
    /// The entities `keep` picks stay exactly as they are, every component of them, whatever the
    /// snapshot holds of them (`keep` is asked about this world's entities, the world entity
    /// included: keeping it keeps every resource). Everything else is as the snapshot has it:
    /// entities it holds are back as they were, the others are gone. What the rewound world
    /// means (references from what came back to what was kept, ticks that are now further in the
    /// past) is the caller's business.
    ///
    /// A snapshot of another partition, or of another schema, is refused. On error the world is
    /// left unchanged.
    pub fn rewind(&mut self, bytes: &[u8], keep: impl Fn(EntityId) -> bool) -> Result<(), SnapshotError> {
        let parsed = self.parse(bytes)?;
        if parsed.partition != self.partition {
            return Err(SnapshotError::Corrupt(format!(
                "a snapshot of partition {} cannot rewind partition {}",
                parsed.partition, self.partition
            )));
        }
        let kept: Vec<EntityId> = self.entities.iter().filter(|&id| keep(id)).collect();
        let is_kept = |id: EntityId| kept.binary_search(&id).is_ok();
        let id_of = |raw: &[u8; 8]| EntityId(u64::from_le_bytes(*raw));

        // Both lists are sorted and free of repeats: a merge keeps them so.
        let mut entities = Vec::with_capacity(parsed.entities.len() + kept.len());
        let (mut i, mut j) = (0, 0);
        while i < parsed.entities.len() || j < kept.len() {
            let from_snapshot = parsed.entities.get(i).map(id_of);
            match (from_snapshot, kept.get(j).copied()) {
                (Some(a), Some(b)) if a == b => {
                    entities.push(a);
                    i += 1;
                    j += 1;
                }
                (Some(a), Some(b)) if a < b => {
                    entities.push(a);
                    i += 1;
                }
                (Some(a), None) => {
                    entities.push(a);
                    i += 1;
                }
                (_, Some(b)) => {
                    entities.push(b);
                    j += 1;
                }
                (None, None) => unreachable!("the loop ends first"),
            }
        }

        // Each column: the snapshot's rows of entities not kept, merged with this world's rows of
        // entities kept, by id.
        let mut merged = Vec::with_capacity(self.columns.len());
        for ((info, column), (ids, values)) in self.schema.components().iter().zip(&self.columns).zip(&parsed.columns) {
            let size = info.size;
            // This world's rows, gone ones (removed, not yet compacted) left out.
            let (rows, bytes) = (column.rows(), column.bytes());
            let (now_ids, now_values): (Vec<EntityId>, Vec<&[u8]>) = rows
                .ids
                .iter()
                .enumerate()
                .filter(|&(row, _)| !rows.is_gone(row))
                .map(|(row, &id)| (id, &bytes[row * size..(row + 1) * size]))
                .unzip();
            let mut out_ids: Vec<u8> = Vec::with_capacity(ids.len() * 8);
            let mut out_values: Vec<u8> = Vec::with_capacity(values.len());
            let (mut a, mut b) = (0, 0);
            loop {
                while a < ids.len() && is_kept(id_of(&ids[a])) {
                    a += 1;
                }
                while b < now_ids.len() && !is_kept(now_ids[b]) {
                    b += 1;
                }
                let next_a = ids.get(a).map(id_of);
                let next_b = now_ids.get(b).copied();
                let take_snapshot = match (next_a, next_b) {
                    (None, None) => break,
                    (Some(x), Some(y)) => x < y,
                    (Some(_), None) => true,
                    (None, Some(_)) => false,
                };
                if take_snapshot {
                    out_ids.extend_from_slice(&ids[a]);
                    out_values.extend_from_slice(&values[a * size..(a + 1) * size]);
                    a += 1;
                } else {
                    out_ids.extend_from_slice(&now_ids[b].0.to_le_bytes());
                    out_values.extend_from_slice(now_values[b]);
                    b += 1;
                }
            }
            merged.push((out_ids, out_values));
        }

        self.next_sequence = self.next_sequence.max(parsed.next_sequence);
        self.entities = Entities::from_sorted(entities);
        for (column, (ids, values)) in self.columns.iter_mut().zip(merged) {
            column.update(&ids, &values);
        }
        Ok(())
    }

    /// Read and check snapshot bytes against this world's schema, changing nothing.
    fn parse<'a>(&self, bytes: &'a [u8]) -> Result<Parsed<'a>, SnapshotError> {
        let mut r = Reader { bytes, pos: 0 };
        if r.take(4)? != MAGIC {
            return Err(SnapshotError::BadMagic);
        }
        let format = r.u32()?;
        if format != FORMAT {
            return Err(SnapshotError::UnsupportedFormat(format));
        }
        let fingerprint = r.u64()?;
        if fingerprint != self.schema.fingerprint() {
            return Err(SnapshotError::SchemaMismatch { expected: self.schema.fingerprint(), found: fingerprint });
        }
        let partition = r.u16()?;
        let tick = r.u64()?;
        let next_sequence = r.u64()?;
        let entities = r.ids()?;
        if entities.first() != Some(&EntityId::WORLD.0.to_le_bytes()) {
            return Err(SnapshotError::Corrupt("the world entity is missing".into()));
        }

        let column_count = r.u32()? as usize;
        if column_count != self.schema.components().len() {
            return Err(SnapshotError::Corrupt(format!(
                "{column_count} columns for a schema of {}",
                self.schema.components().len()
            )));
        }
        let mut columns = Vec::with_capacity(column_count);
        for info in self.schema.components() {
            let name_len = r.u16()? as usize;
            let name = r.take(name_len)?;
            let version = r.u32()?;
            let size = r.u32()? as usize;
            if name != info.name.as_bytes() || version != info.version || size != info.size {
                return Err(SnapshotError::Corrupt(format!(
                    "column `{}` v{version} ({size} bytes) where `{}` v{} ({} bytes) was expected",
                    String::from_utf8_lossy(name),
                    info.name,
                    info.version,
                    info.size
                )));
            }
            let ids = r.ids()?;
            let values = r.take(ids.len().checked_mul(size).ok_or(SnapshotError::Truncated)?)?;
            if !all_alive(entities, ids) {
                return Err(SnapshotError::Corrupt(format!("`{}` belongs to an entity that is not alive", info.name)));
            }
            columns.push((ids, values));
        }
        if r.pos != bytes.len() {
            return Err(SnapshotError::Corrupt(format!("{} trailing bytes", bytes.len() - r.pos)));
        }
        Ok(Parsed { partition, tick, next_sequence, entities, columns })
    }
}

/// Both lists were checked to be strictly increasing. Continue from the last match, galloping
/// over gaps: dense columns take one comparison per row, while a sparse column skips large
/// stretches without scanning every live entity or restarting a binary search for every row.
fn all_alive(mut entities: &[[u8; 8]], ids: &[[u8; 8]]) -> bool {
    if ids.len() > entities.len() {
        return false;
    }
    // A handful of components in a large world is cheaper to probe directly than to gallop
    // through a large gap before each one. Dense and moderately sparse columns use the merge.
    if ids.len().saturating_mul(16) < entities.len() {
        return ids
            .iter()
            .all(|id| entities.binary_search_by_key(&u64::from_le_bytes(*id), |id| u64::from_le_bytes(*id)).is_ok());
    }
    for id in ids {
        if entities.first() == Some(id) {
            entities = &entities[1..];
            continue;
        }
        let target = u64::from_le_bytes(*id);
        let mut step = 1usize;
        while step < entities.len() && u64::from_le_bytes(entities[step]) < target {
            step = step.saturating_mul(2);
        }
        let start = step / 2;
        let end = step.saturating_add(1).min(entities.len());
        let row = start + entities[start..end].partition_point(|id| u64::from_le_bytes(*id) < target);
        if entities.get(row) != Some(id) {
            return false;
        }
        entities = &entities[row + 1..];
    }
    true
}

/// Snapshot bytes, checked against a schema and split into their parts (borrowed, not copied).
struct Parsed<'a> {
    partition: u16,
    tick: u64,
    next_sequence: u64,
    entities: &'a [[u8; 8]],
    /// Per schema component: its ids and its values.
    columns: Vec<(&'a [[u8; 8]], &'a [u8])>,
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], SnapshotError> {
        let end = self.pos.checked_add(n).ok_or(SnapshotError::Truncated)?;
        let slice = self.bytes.get(self.pos..end).ok_or(SnapshotError::Truncated)?;
        self.pos = end;
        Ok(slice)
    }

    fn u16(&mut self) -> Result<u16, SnapshotError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().expect("2 bytes")))
    }

    fn u32(&mut self) -> Result<u32, SnapshotError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4 bytes")))
    }

    fn u64(&mut self) -> Result<u64, SnapshotError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("8 bytes")))
    }

    fn ids(&mut self) -> Result<&'a [[u8; 8]], SnapshotError> {
        let count = self.u32()? as usize;
        let raw = self.take(count.checked_mul(8).ok_or(SnapshotError::Truncated)?)?;
        let ids = raw.as_chunks::<8>().0;
        if !ids.is_sorted_by(|a, b| u64::from_le_bytes(*a) < u64::from_le_bytes(*b)) {
            return Err(SnapshotError::Corrupt("entity ids are not strictly increasing".into()));
        }
        Ok(ids)
    }
}
