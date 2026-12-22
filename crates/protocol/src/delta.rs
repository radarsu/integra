//! Lossless references into a snapshot the client holds. Canonical snapshots are compared
//! section by section (the header, the list of entities, each column's ids and its values),
//! aligned before they are compared: inserting an entity must not resend every later column.
//!
//! **What a snapshot's maker knows is not found out again.** A snapshot comes as a [`Cut`]: its
//! bytes, where its list of entities and each of its columns end, and for each, when its maker
//! knows it (`integra_kernel::ViewCache::take_marks`: a client's view keeps every column the tick did
//! not touch), a token for the bytes it holds. Two sections with the same token hold the same
//! bytes, so the delta of one against the other is one copy, written without reading either; only
//! the sections whose tokens differ, or are not known (0), are read, their headers parsed and
//! their bytes compared. Whichever snapshot the client holds will do as the other side (the last
//! one sent, an older one it acknowledged, one whole states were dropped since): a token says
//! which bytes, not since when. The instructions written are the same either way, to the byte
//! (`crate::reference`).
use std::ops::Range;

use integra_kernel::SectionMark;

use crate::{DecodeError, MAX_SNAPSHOT_BYTES};

/// How a canonical snapshot starts (the kernel's format 1), and the bytes of its header.
const MAGIC: &[u8; 8] = b"INTG\x01\0\0\0";
const HEADER: usize = 34;

/// A snapshot as a state carries it (`integra_kernel::Snapshot` bytes: a client's view of its
/// world, as it was cut), with where its sections are: what a [`crate::StateEncoder`] encodes,
/// and keeps (shared, never copied) for the states after it to reference.
#[derive(Debug)]
pub struct Cut {
    snapshot: Vec<u8>,
    /// Its list of entities, then each of its columns: where each ends and its token (0: not
    /// known). `None`: not a canonical snapshot, compared as bytes.
    marks: Option<Vec<SectionMark>>,
}

impl Cut {
    /// `snapshot`, its sections found by reading it once (their tokens unknown: every one is
    /// compared by its bytes).
    pub fn new(snapshot: Vec<u8>) -> Cut {
        let marks = parse(&snapshot);
        Cut { snapshot, marks }
    }

    /// `snapshot` with the `marks` its maker has of it (`integra_kernel::ViewCache::take_marks`, of
    /// these very bytes): nothing of it is read. Marks that do not fit the bytes are let go, and
    /// its sections found as [`Cut::new`] finds them.
    pub fn marked(snapshot: Vec<u8>, marks: Vec<SectionMark>) -> Cut {
        if !fits(&snapshot, &marks) {
            return Cut::new(snapshot);
        }
        debug_assert!(
            parse(&snapshot).is_some_and(|read| read.iter().map(|m| m.end).eq(marks.iter().map(|m| m.end))),
            "a snapshot's marks are not where its sections end"
        );
        Cut { snapshot, marks: Some(marks) }
    }

    /// The snapshot's bytes.
    pub fn snapshot(&self) -> &[u8] {
        &self.snapshot
    }

    pub fn into_snapshot(self) -> Vec<u8> {
        self.snapshot
    }

    /// The fingerprint of the schema its snapshot says it is of (0 if it is not a canonical
    /// snapshot): cuts of one schema have the same columns, in the same order.
    pub fn schema(&self) -> u64 {
        match &self.marks {
            Some(_) => u64::from_le_bytes(self.snapshot[8..16].try_into().expect("eight bytes")),
            None => 0,
        }
    }

    /// How many columns it has (0 if it is not a canonical snapshot): as many as a [`Weights`] of
    /// it counts.
    pub fn columns(&self) -> usize {
        self.marks.as_ref().map_or(0, |marks| marks.len() - 1)
    }

    /// The name of each of its columns (its components), in their order: whose bytes
    /// [`Weights::columns`] counts, read from the snapshot (for whoever shows them, when it does).
    pub fn column_names(&self) -> Vec<String> {
        let Some(marks) = &self.marks else { return Vec::new() };
        (0..marks.len() - 1)
            .map(|column| {
                let name = Column::at(&self.snapshot, span(marks, column).start).map_or(&[][..], |c| c.name);
                String::from_utf8_lossy(name).into_owned()
            })
            .collect()
    }
}

/// Whether two sections are known to hold the same bytes.
fn same(a: SectionMark, b: SectionMark) -> bool {
    a.token != 0 && a.token == b.token
}

/// Where column `column` is in the snapshot `marks` are of.
fn span(marks: &[SectionMark], column: usize) -> Range<usize> {
    let start = if column == 0 { marks[0].end + 4 } else { marks[column].end };
    start..marks[column + 1].end
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

/// Whether `marks` are of a canonical snapshot laid out as `bytes` are: its magic, as many
/// columns as it says, one after another to its end.
fn fits(bytes: &[u8], marks: &[SectionMark]) -> bool {
    let Some((entities, columns)) = marks.split_first() else { return false };
    if bytes.get(..8) != Some(&MAGIC[..]) || entities.end < HEADER + 4 || u32_at(bytes, entities.end) != Some(columns.len())
    {
        return false;
    }
    let mut at = entities.end + 4;
    for column in columns {
        // A column has at least its name's length, its version, its values' size and its count.
        if column.end < at + 14 {
            return false;
        }
        at = column.end;
    }
    at == bytes.len()
}

/// The sections of `bytes` if they are a canonical snapshot (the kernel's format 1), read from
/// them. This is only an encoding hint, not a wire parser: unknown or truncated formats simply
/// use the generic byte diff and still round-trip exactly.
fn parse(bytes: &[u8]) -> Option<Vec<SectionMark>> {
    if bytes.get(..8)? != MAGIC {
        return None;
    }
    let entities = (HEADER + 4).checked_add(u32_at(bytes, HEADER)?.checked_mul(8)?)?;
    let columns = u32_at(bytes, entities)?;
    let mut cursor = entities + 4;
    // A column needs at least its name length, version, size and row count.
    if columns > (bytes.len() - cursor) / 14 {
        return None;
    }
    let mut marks = Vec::with_capacity(columns + 1);
    marks.push(SectionMark { end: entities, token: 0 });
    for _ in 0..columns {
        cursor = Column::at(bytes, cursor)?.end;
        marks.push(SectionMark { end: cursor, token: 0 });
    }
    (cursor == bytes.len()).then_some(marks)
}

/// One column of a canonical snapshot, as its own header lays it out: its name, version, values'
/// size and count from `start`, the ids of its rows up to `values`, then their values up to `end`.
struct Column<'a> {
    start: usize,
    values: usize,
    end: usize,
    size: usize,
    ids: &'a [[u8; 8]],
    name: &'a [u8],
}

impl<'a> Column<'a> {
    /// The column that starts at `start` of `bytes`, if all of it is there.
    fn at(bytes: &'a [u8], start: usize) -> Option<Column<'a>> {
        let named = start.checked_add(2)?;
        let name = u16::from_le_bytes(bytes.get(start..named)?.try_into().ok()?) as usize;
        let name_bytes = bytes.get(named..named + name)?;
        let size = u32_at(bytes, named + name + 4)?;
        let count = u32_at(bytes, named + name + 8)?;
        let ids = named + name + 12;
        let values = ids.checked_add(count.checked_mul(8)?)?;
        let end = values.checked_add(count.checked_mul(size)?)?;
        bytes.get(values..end)?;
        Some(Column { start, values, end, size, ids: bytes.get(ids..values)?.as_chunks::<8>().0, name: name_bytes })
    }
}

/// The instructions that make `snapshot` of `previous`, written to `out` (replaced).
pub(super) fn encode(previous: &Cut, snapshot: &Cut, out: &mut Vec<u8>, mut weights: Option<&mut Weights>) {
    let (old, new) = (&previous.snapshot[..], &snapshot.snapshot[..]);
    out.clear();
    put(new.len(), out);
    if let Some(weights) = weights.as_deref_mut() {
        weights.start(snapshot);
    }
    let mut to = Instructions { out, target: new, pending: None, source_end: 0, weights, column: None, rows: None };
    match (&previous.marks, &snapshot.marks) {
        (Some(was), Some(now)) => {
            let (was_entities, entities) = (was[0].end, now[0].end);
            diff(&old[..HEADER], &new[..HEADER], 0, 0, &mut to);
            if same(was[0], now[0]) && was_entities == entities {
                debug_assert!(old[HEADER..entities] == new[HEADER..entities], "one token, two lists of entities");
                to.unread(HEADER, entities - HEADER);
            } else {
                diff(&old[HEADER..was_entities], &new[HEADER..entities], HEADER, HEADER, &mut to);
            }
            diff(&old[was_entities..was_entities + 4], &new[entities..entities + 4], was_entities, entities, &mut to);
            for column in 0..now.len() - 1 {
                to.column = Some(column);
                to.rows = None;
                let there = span(now, column);
                let Some(here) = (column + 1 < was.len()).then(|| span(was, column)) else {
                    // A column the baseline does not have.
                    match Column::at(new, there.start).filter(|b| b.end == there.end) {
                        Some(b) => {
                            to.literal(b.start, b.values - b.start);
                            to.rows = Some((b.values, b.size, b.ids));
                            to.literal(b.values, b.end - b.values);
                        }
                        None => to.literal(there.start, there.len()),
                    }
                    continue;
                };
                if same(was[column + 1], now[column + 1]) && here.len() == there.len() {
                    debug_assert!(old[here.clone()] == new[there.clone()], "one token, two columns");
                    to.unread(here.start, here.len());
                    continue;
                }
                let read = (
                    Column::at(old, here.start).filter(|a| a.end == here.end),
                    Column::at(new, there.start).filter(|b| b.end == there.end),
                );
                let (Some(a), Some(b)) = read else {
                    diff(&old[here.clone()], &new[there.clone()], here.start, there.start, &mut to);
                    continue;
                };
                // Isolate ids from values: adding a row shifts the values inside this column too.
                diff(&old[a.start..a.values], &new[b.start..b.values], a.start, b.start, &mut to);
                to.rows = Some((b.values, b.size, b.ids));
                // Unchanged row lists compare as a single byte slice; changed lists are merged
                // only when an entity actually entered or left.
                if a.ids != b.ids || a.size != b.size {
                    diff_rows(old, new, &a, &b, &mut to);
                } else {
                    diff(&old[a.values..a.end], &new[b.values..b.end], a.values, b.values, &mut to);
                }
            }
        }
        _ => diff(old, new, 0, 0, &mut to),
    }
    to.flush();
}

// Each instruction is (byte_count << 1 | copy_bit), followed by either a zigzag source skip
// from the end of the previous copy, or literal bytes. Nearby references then cost one byte.
// No implicit in-place data survives: removed entities/components disappear.
enum Pending {
    Copy { offset: usize, len: usize },
    Literal { offset: usize, len: usize },
}

struct Instructions<'a> {
    out: &'a mut Vec<u8>,
    target: &'a [u8],
    pending: Option<Pending>,
    source_end: usize,
    /// Where literal bytes are counted, if they are ([`Weights`]): the column being diffed
    /// (`None`: the header or the list of entities), and, in a column's values, where its rows
    /// start, their size and ids (to count by entity).
    weights: Option<&'a mut Weights>,
    column: Option<usize>,
    rows: Option<(usize, usize, &'a [[u8; 8]])>,
}

/// Where a state's bytes went, by what holds them ([`crate::StateEncoder::encode_cut`]):
/// each column of the snapshot (a component type) with its bytes in the snapshot and the literal
/// bytes the delta carries for it (what changed since the baseline; all of it in a full state),
/// and, if asked, the literal bytes of each entity's rows. Compression works on the whole
/// payload, so a column's share of the wire is estimated as its share of the literal bytes.
#[derive(Debug, Default, Clone)]
pub struct Weights {
    /// Count literal bytes by entity too ([`Weights::entities`]).
    pub by_entity: bool,
    /// Whether the state went whole (no baseline).
    pub full: bool,
    /// The snapshot's bytes, the payload's before compression and the encoded message's.
    pub snapshot: usize,
    pub payload: usize,
    pub wire: usize,
    /// Every column of the snapshot, in its order: numbers only, each state's written over the
    /// last's. [`Cut::column_names`] names them, for whoever shows them.
    pub columns: Vec<ColumnWeight>,
    /// Literal bytes of the header and the list of entities.
    pub other: usize,
    /// The snapshot's bytes that were not read: of the sections their marks told unchanged.
    pub unread: usize,
    /// Literal bytes of each entity's rows, by entity id, when [`Weights::by_entity`].
    pub entities: std::collections::BTreeMap<u64, usize>,
}

/// One column's part of a state ([`Weights`]).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ColumnWeight {
    /// Its bytes in the snapshot (name, ids and values).
    pub snapshot: usize,
    /// The literal bytes the payload carries for it.
    pub literal: usize,
}

impl Weights {
    /// Literal bytes in all.
    pub fn literal(&self) -> usize {
        self.other + self.columns.iter().map(|c| c.literal).sum::<usize>()
    }

    /// Start weighing `cut` (its columns sized, nothing literal yet).
    fn start(&mut self, cut: &Cut) {
        self.other = 0;
        self.unread = 0;
        self.entities.clear();
        self.snapshot = cut.snapshot.len();
        self.columns.clear();
        if let Some(marks) = &cut.marks {
            let sized = |column| ColumnWeight { snapshot: span(marks, column).len(), literal: 0 };
            self.columns.extend((0..marks.len() - 1).map(sized));
        }
    }

    /// The whole of `cut` is literal (a full state).
    pub(crate) fn whole(&mut self, cut: &Cut) {
        self.start(cut);
        let Some(marks) = &cut.marks else {
            self.other = cut.snapshot.len();
            return;
        };
        self.other = marks[0].end + 4;
        for (column, weight) in self.columns.iter_mut().enumerate() {
            weight.literal = weight.snapshot;
            if self.by_entity
                && let Some(read) = Column::at(&cut.snapshot, span(marks, column).start)
            {
                for id in read.ids {
                    *self.entities.entry(u64::from_le_bytes(*id)).or_default() += read.size;
                }
            }
        }
    }
}

impl Instructions<'_> {
    /// Count `len` literal bytes at `offset` of the target where they belong.
    fn weigh(&mut self, offset: usize, len: usize) {
        let Some(weights) = self.weights.as_deref_mut() else { return };
        match self.column.and_then(|c| weights.columns.get_mut(c)) {
            Some(column) => column.literal += len,
            None => weights.other += len,
        }
        if let (true, Some((start, size, ids))) = (weights.by_entity, self.rows)
            && size > 0
        {
            let (mut at, end) = (offset, offset + len);
            while at < end {
                let row = (at - start) / size;
                let row_end = (start + (row + 1) * size).min(end);
                if let Some(id) = ids.get(row) {
                    *weights.entities.entry(u64::from_le_bytes(*id)).or_default() += row_end - at;
                }
                at = row_end;
            }
        }
    }

    /// A copy of a section its marks tell unchanged: none of it was read.
    fn unread(&mut self, offset: usize, len: usize) {
        if let Some(weights) = self.weights.as_deref_mut() {
            weights.unread += len;
        }
        self.copy(offset, len);
    }

    fn copy(&mut self, offset: usize, len: usize) {
        if len == 0 {
            return;
        }
        if let Some(Pending::Copy { offset: start, len: count }) = &mut self.pending
            && *start + *count == offset
        {
            *count += len;
            return;
        }
        self.flush();
        self.pending = Some(Pending::Copy { offset, len });
    }

    fn literal(&mut self, offset: usize, len: usize) {
        if len == 0 {
            return;
        }
        self.weigh(offset, len);
        if let Some(Pending::Literal { offset: start, len: count }) = &mut self.pending
            && *start + *count == offset
        {
            *count += len;
            return;
        }
        self.flush();
        self.pending = Some(Pending::Literal { offset, len });
    }

    fn flush(&mut self) {
        match self.pending.take() {
            Some(Pending::Copy { offset, len }) => {
                put(len * 2 + 1, self.out);
                let skip = offset as i64 - self.source_end as i64;
                put(((skip << 1) ^ (skip >> 63)) as usize, self.out);
                self.source_end = offset + len;
            }
            Some(Pending::Literal { offset, len }) => {
                put(len * 2, self.out);
                self.out.extend_from_slice(&self.target[offset..offset + len]);
            }
            None => {}
        }
    }
}

fn diff(old: &[u8], new: &[u8], offset: usize, target: usize, out: &mut Instructions<'_>) {
    if old == new {
        out.copy(offset, new.len());
        return;
    }
    // A shared suffix remains reusable even when an insertion changed the section's length.
    let prefix = shared_edge(old, new, false);
    out.copy(offset, prefix);
    let suffix = shared_edge(&old[prefix..], &new[prefix..], true);
    let end = new.len() - suffix;
    let mut cursor = prefix;
    while cursor < end {
        let start = cursor;
        let equal = old.get(cursor) == Some(&new[cursor]);
        cursor += 1;
        if equal {
            cursor = equal_until(old, new, cursor, end);
            if cursor - start >= 8 + usize::from(integra_kernel::fault!("protocol.delta_eight_byte_run_literal")) {
                out.copy(offset + start, cursor - start);
            } else {
                out.literal(target + start, cursor - start);
            }
        } else {
            // Absorb short equal gaps rather than sending an instruction for every float byte.
            let mut last_change = cursor;
            while cursor < end && cursor - last_change < 8 {
                if old.get(cursor) != Some(&new[cursor]) {
                    last_change = cursor + 1;
                }
                cursor += 1;
            }
            cursor = last_change;
            out.literal(target + start, cursor - start);
        }
    }
    out.copy(offset + old.len() - suffix, suffix);
}

/// The first index from `from` on, below `end`, where `old` (which may end sooner) differs from
/// `new`; `end` if none. Eight bytes at a time: a changed column is mostly runs of equal bytes
/// between the few that moved.
fn equal_until(old: &[u8], new: &[u8], mut from: usize, end: usize) -> usize {
    let limit = end.min(old.len());
    while from + 8 <= limit {
        let a = u64::from_le_bytes(old[from..from + 8].try_into().expect("8 bytes"));
        let b = u64::from_le_bytes(new[from..from + 8].try_into().expect("8 bytes"));
        if a != b {
            return from + ((a ^ b).trailing_zeros() / 8) as usize;
        }
        from += 8;
    }
    while from < limit && old[from] == new[from] {
        from += 1;
    }
    from
}

/// Compare whole blocks at the edges, then locate the first differing byte. Static tails can
/// span megabytes; comparing them a byte and a branch at a time dominates a sparse update.
fn shared_edge(a: &[u8], b: &[u8], reverse: bool) -> usize {
    let n = a.len().min(b.len());
    let mut same = 0;
    while n - same >= 32 {
        let (x, y) = if reverse { (a.len() - same - 32, b.len() - same - 32) } else { (same, same) };
        if a[x..x + 32] != b[y..y + 32] {
            break;
        }
        same += 32;
    }
    while same < n {
        let (x, y) = if reverse { (a.len() - same - 1, b.len() - same - 1) } else { (same, same) };
        if a[x] != b[y] {
            break;
        }
        same += 1;
    }
    same
}

/// Merge changed row lists by stable entity id, diffing each common run as one slice. Neither
/// an insertion nor a removal shifts the comparison of the rows after it. `a` is the column in
/// `old`, `b` in `new`.
fn diff_rows(old: &[u8], new: &[u8], a: &Column<'_>, b: &Column<'_>, out: &mut Instructions<'_>) {
    let (mut i, mut j) = (0, 0);
    while j < b.ids.len() {
        let id = u64::from_le_bytes(b.ids[j]);
        while i < a.ids.len() && u64::from_le_bytes(a.ids[i]) < id {
            i += 1;
        }
        if i < a.ids.len() && a.ids[i] == b.ids[j] {
            let (start_i, start_j) = (i, j);
            i += 1;
            j += 1;
            while i < a.ids.len() && j < b.ids.len() && a.ids[i] == b.ids[j] {
                i += 1;
                j += 1;
            }
            let (from, to) = (a.values + start_i * a.size, b.values + start_j * b.size);
            diff(&old[from..a.values + i * a.size], &new[to..b.values + j * b.size], from, to, out);
        } else {
            out.literal(b.values + j * b.size, b.size);
            j += 1;
        }
    }
}

pub(super) fn decode(previous: &[u8], mut bytes: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let len = take(&mut bytes)?;
    if len > MAX_SNAPSHOT_BYTES {
        return Err(bad("snapshot too large"));
    }
    let mut out = Vec::with_capacity(len);
    let mut source_end = 0;
    while !bytes.is_empty() {
        let op = take(&mut bytes)?;
        let count = op >> 1;
        if count == 0 || count > len - out.len() {
            return Err(bad("invalid delta length"));
        }
        if op & 1 != 0 {
            let skip = take(&mut bytes)? as i64;
            let skip = (skip >> 1) ^ -(skip & 1);
            let offset = usize::try_from(source_end as i64 + skip).map_err(|_| bad("negative delta reference"))?;
            let data =
                previous.get(offset..).and_then(|b| b.get(..count)).ok_or_else(|| bad("invalid delta reference"))?;
            out.extend_from_slice(data);
            source_end = offset + count;
        } else {
            let data = bytes.get(..count).ok_or_else(|| bad("truncated delta literal"))?;
            out.extend_from_slice(data);
            bytes = &bytes[count..];
        }
    }
    if out.len() != len {
        return Err(bad("incomplete delta"));
    }
    Ok(out)
}

fn bad(reason: &str) -> DecodeError {
    DecodeError(reason.into())
}

pub(super) fn put(mut n: usize, out: &mut Vec<u8>) {
    while n > 128 || (n == 128 && !integra_kernel::fault!("protocol.varint_128_one_byte")) {
        out.push((n as u8 & 127) | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

pub(super) fn take(bytes: &mut &[u8]) -> Result<usize, DecodeError> {
    let mut n = 0u32;
    for shift in (0..35).step_by(7) {
        let (&byte, rest) = bytes.split_first().ok_or_else(|| bad("truncated delta"))?;
        *bytes = rest;
        if shift == 28 && byte > 15 {
            return Err(bad("delta integer overflow"));
        }
        n |= u32::from(byte & 127) << shift;
        if byte < 128 {
            return Ok(n as usize);
        }
    }
    Err(bad("delta integer overflow"))
}
