//! The state encoder as it was before it went by what a snapshot's maker knows of its sections
//! ([`crate::Cut`]): every snapshot parsed whole for every state, every section compared byte by
//! byte, the snapshot copied to be kept. It is here to hold [`crate::StateEncoder`] to it and for
//! nothing else: the same states in, the same bytes out and the same [`Weights`], whatever the
//! baseline (this crate's tests; a whole fight with `Setup::verify`, in
//! `games/shinobi-society/rules/benches/fight`), and to time one against the other (the `bandwidth`
//! bench). Nothing sends what it writes. Only with the `reference` feature, and in this crate's
//! tests.
use crate::{BASELINES, Baseline, Said, ServerMsg, StateCompression, StateMsg, StateUpdate, Travel, encode};

/// A state encoded and kept: its number, snapshot and the signals first sent with it.
struct Kept {
    id: u64,
    snapshot: Vec<u8>,
    signals: Vec<u8>,
}

/// [`crate::StateEncoder`] as it was ([module docs](self)).
#[derive(Default)]
pub struct Encoder {
    kept: std::collections::VecDeque<Kept>,
    id: u64,
    compression: StateCompression,
    baseline: Baseline,
    acknowledged: u64,
}

impl Encoder {
    pub fn new(compression: StateCompression) -> Self {
        Self { compression, ..Self::default() }
    }

    pub fn acknowledged(compression: StateCompression) -> Self {
        Self { compression, baseline: Baseline::Acknowledged, ..Self::default() }
    }

    pub fn reset(&mut self) {
        self.kept.clear();
    }

    pub fn acknowledge(&mut self, id: u64) {
        if id > self.acknowledged && self.kept.iter().any(|k| k.id == id) {
            self.acknowledged = id;
            while self.kept.front().is_some_and(|k| k.id < id) {
                self.kept.pop_front();
            }
        }
    }

    /// `state` encoded with `travel`, carrying `signals` instead of its own, and saying where
    /// the bytes went if given `weights` (replaced).
    pub fn encode(
        &mut self,
        state: &StateMsg,
        travel: Travel,
        signals: &[u8],
        mut weights: Option<&mut Weights>,
    ) -> Vec<u8> {
        let reference = match self.baseline {
            Baseline::Sent => self.kept.back(),
            Baseline::Acknowledged => self.kept.front().filter(|k| k.id == self.acknowledged),
        };
        let mut payload = Vec::new();
        let mut base = None;
        if let Some(reference) = reference {
            payload = delta(&reference.snapshot, &state.snapshot, weights.as_deref_mut());
            if payload.len() + 10 < state.snapshot.len() {
                base = Some(reference.id);
            }
        }
        if base.is_none() {
            payload.clear();
            payload.extend_from_slice(&state.snapshot);
            if let Some(weights) = weights.as_deref_mut() {
                weights.whole(&state.snapshot);
            }
        }
        let unpacked = payload.len();
        self.id += 1;
        let mut said: Vec<Said> = match self.baseline {
            Baseline::Sent => Vec::new(),
            Baseline::Acknowledged => self
                .kept
                .iter()
                .filter(|k| k.id > self.acknowledged && !k.signals.is_empty())
                .map(|k| Said { state: k.id, bytes: k.signals.clone() })
                .collect(),
        };
        if !signals.is_empty() {
            said.push(Said { state: self.id, bytes: signals.to_vec() });
        }
        let keep = match self.baseline {
            Baseline::Sent => 1,
            Baseline::Acknowledged => BASELINES + 1,
        };
        let mut kept = if self.kept.len() >= keep {
            let oldest = match self.kept.front() {
                Some(front) if self.baseline == Baseline::Acknowledged && front.id == self.acknowledged => 1,
                _ => 0,
            };
            self.kept.remove(oldest).expect("kept")
        } else {
            Kept { id: 0, snapshot: Vec::new(), signals: Vec::new() }
        };
        kept.id = self.id;
        kept.snapshot.clone_from(&state.snapshot);
        kept.signals.clear();
        if self.baseline == Baseline::Acknowledged {
            kept.signals.extend_from_slice(signals);
        }
        self.kept.push_back(kept);
        let (payload, compression) = pack(payload, self.compression);
        let bytes = encode(&ServerMsg::Update(StateUpdate {
            id: self.id,
            base,
            ack: state.ack,
            queued: state.queued,
            buffered_ms: state.buffered_ms,
            travel,
            compression,
            payload,
            signals: said,
        }));
        if let Some(weights) = weights {
            weights.full = base.is_none();
            weights.payload = unpacked;
            weights.wire = bytes.len();
        }
        bytes
    }
}

fn pack(bytes: Vec<u8>, compression: StateCompression) -> (Vec<u8>, StateCompression) {
    if compression == StateCompression::Lz4 && bytes.len() >= 64 {
        let compressed = lz4_flex::compress_prepend_size(&bytes);
        if compressed.len() < bytes.len() {
            return (compressed, StateCompression::Lz4);
        }
    }
    (bytes, StateCompression::None)
}

fn delta(previous: &[u8], snapshot: &[u8], weights: Option<&mut Weights>) -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    put(snapshot.len(), &mut out);
    let mut instructions =
        Instructions { out, target: snapshot, pending: None, source_end: 0, weights, column: None, rows: None };
    if let Some(weights) = instructions.weights.as_deref_mut() {
        weights.start(snapshot);
    }
    match (sections(previous), sections(snapshot)) {
        (Some(old), Some(new)) => {
            let mut old = old.into_iter().peekable();
            for section in new {
                instructions.enter(&section);
                while old.peek().is_some_and(|s| s.key < section.key) {
                    old.next();
                }
                if old.peek().is_some_and(|s| s.key == section.key) {
                    let base = old.next().unwrap();
                    match (&base.rows, &section.rows) {
                        (Some(a), Some(b)) if a.ids != b.ids || a.size != b.size => {
                            diff_rows(&base, &section, &mut instructions);
                        }
                        _ => diff(base.bytes, section.bytes, base.offset, section.offset, &mut instructions),
                    }
                } else {
                    instructions.literal(section.offset, section.bytes.len());
                }
            }
        }
        _ => diff(previous, snapshot, 0, 0, &mut instructions),
    }
    instructions.flush();
    instructions.out
}

// Each instruction is (byte_count << 1 | copy_bit), followed by either a zigzag source skip
// from the end of the previous copy, or literal bytes. Nearby references then cost one byte.
// No implicit in-place data survives: removed entities/components disappear.
enum Pending {
    Copy { offset: usize, len: usize },
    Literal { offset: usize, len: usize },
}

struct Instructions<'a> {
    out: Vec<u8>,
    target: &'a [u8],
    pending: Option<Pending>,
    source_end: usize,
    /// Where literal bytes are counted, if they are ([`Weights`]): the column of the section
    /// being diffed (`None`: the header or the list of entities), and, in a column's values, where
    /// its rows start, their size and ids (to count by entity).
    weights: Option<&'a mut Weights>,
    column: Option<usize>,
    rows: Option<(usize, usize, &'a [[u8; 8]])>,
}

/// Where a state's bytes went, by what holds them ([`Encoder::encode`]):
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
    /// Every column of the snapshot, in its order.
    pub columns: Vec<ColumnWeight>,
    /// Literal bytes of the header and the list of entities.
    pub other: usize,
    /// Literal bytes of each entity's rows, by entity id, when [`Weights::by_entity`].
    pub entities: std::collections::BTreeMap<u64, usize>,
}

/// One column's part of a state ([`Weights`]).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ColumnWeight {
    /// The component's name.
    pub name: String,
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

    /// Start weighing the snapshot `bytes` (its columns named and sized, nothing literal yet).
    fn start(&mut self, bytes: &[u8]) {
        self.other = 0;
        self.entities.clear();
        self.snapshot = bytes.len();
        let Some(parts) = sections(bytes) else {
            self.columns.clear();
            return;
        };
        let mut count = 0;
        for part in parts.iter().filter(|p| p.key.0 >= 3) {
            let column = part.key.0 - 3;
            if part.key.1 == 0 {
                let name = part.name;
                match self.columns.get_mut(column) {
                    Some(c) if c.name.as_bytes() == name => {
                        c.snapshot = 0;
                        c.literal = 0;
                    }
                    Some(c) => {
                        *c =
                            ColumnWeight { name: String::from_utf8_lossy(name).into_owned(), ..ColumnWeight::default() }
                    }
                    None => self.columns.push(ColumnWeight {
                        name: String::from_utf8_lossy(name).into_owned(),
                        ..ColumnWeight::default()
                    }),
                }
                count = column + 1;
            }
            self.columns[column].snapshot += part.bytes.len();
        }
        self.columns.truncate(count);
    }

    /// The whole snapshot `bytes` is literal (a full state).
    fn whole(&mut self, bytes: &[u8]) {
        self.start(bytes);
        let Some(parts) = sections(bytes) else {
            self.other = bytes.len();
            return;
        };
        for part in &parts {
            match part.key.0 {
                0..3 => self.other += part.bytes.len(),
                c => self.columns[c - 3].literal += part.bytes.len(),
            }
            if self.by_entity
                && let Some(rows) = &part.rows
            {
                for id in rows.ids {
                    *self.entities.entry(u64::from_le_bytes(*id)).or_default() += rows.size;
                }
            }
        }
    }
}

impl<'a> Instructions<'a> {
    /// Literal bytes from here on are `section`'s.
    fn enter(&mut self, section: &Section<'a>) {
        self.column = section.key.0.checked_sub(3);
        self.rows = section.rows.as_ref().map(|r| (section.offset, r.size, r.ids));
    }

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
                put(len * 2 + 1, &mut self.out);
                let skip = offset as i64 - self.source_end as i64;
                put(((skip << 1) ^ (skip >> 63)) as usize, &mut self.out);
                self.source_end = offset + len;
            }
            Some(Pending::Literal { offset, len }) => {
                put(len * 2, &mut self.out);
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
            if cursor - start >= 8 {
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
/// an insertion nor a removal shifts the comparison of the rows after it.
fn diff_rows(old: &Section<'_>, new: &Section<'_>, out: &mut Instructions<'_>) {
    let (a, b) = (old.rows.as_ref().unwrap(), new.rows.as_ref().unwrap());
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
            diff(
                &old.bytes[start_i * a.size..i * a.size],
                &new.bytes[start_j * b.size..j * b.size],
                old.offset + start_i * a.size,
                new.offset + start_j * b.size,
                out,
            );
        } else {
            out.literal(new.offset + j * b.size, b.size);
            j += 1;
        }
    }
}

fn put(mut n: usize, out: &mut Vec<u8>) {
    while n >= 128 {
        out.push((n as u8 & 127) | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

// The kernel's canonical format-1 layout. This is only an encoding hint, not a wire parser:
// unknown/truncated formats simply use the generic byte diff and still round-trip exactly.
struct Section<'a> {
    key: (usize, u8, u64),
    offset: usize,
    bytes: &'a [u8],
    rows: Option<RowValues<'a>>,
    /// A column's name, in the section of its ids (empty elsewhere).
    name: &'a [u8],
}

struct RowValues<'a> {
    ids: &'a [[u8; 8]],
    size: usize,
}

fn sections(bytes: &[u8]) -> Option<Vec<Section<'_>>> {
    if bytes.get(..8)? != b"INTG\x01\0\0\0" {
        return None;
    }
    let mut cursor = 34;
    let mut parts = vec![Section { key: (0, 0, 0), offset: 0, bytes: bytes.get(..cursor)?, rows: None, name: &[] }];
    fn u32_at(bytes: &[u8], cursor: &mut usize) -> Option<usize> {
        let n = u32::from_le_bytes(bytes.get(*cursor..*cursor + 4)?.try_into().ok()?) as usize;
        *cursor += 4;
        Some(n)
    }
    let start = cursor;
    let count = u32_at(bytes, &mut cursor)?;
    cursor = cursor.checked_add(count.checked_mul(8)?)?;
    parts.push(Section { key: (1, 0, 0), offset: start, bytes: bytes.get(start..cursor)?, rows: None, name: &[] });
    let start = cursor;
    let columns = u32_at(bytes, &mut cursor)?;
    parts.push(Section { key: (2, 0, 0), offset: start, bytes: bytes.get(start..cursor)?, rows: None, name: &[] });
    // A column needs at least its name length, version, size and row count.
    if columns > (bytes.len() - cursor) / 14 {
        return None;
    }
    for column in 0..columns {
        let start = cursor;
        let name = u16::from_le_bytes(bytes.get(cursor..cursor + 2)?.try_into().ok()?) as usize;
        let name_bytes = bytes.get(cursor + 2..cursor + 2 + name)?;
        cursor = cursor.checked_add(2 + name + 4)?;
        let size = u32_at(bytes, &mut cursor)?;
        let count = u32_at(bytes, &mut cursor)?;
        let ids = cursor;
        let ids_end = cursor.checked_add(count.checked_mul(8)?)?;
        let end = ids_end.checked_add(count.checked_mul(size)?)?;
        // Isolate ids from values: adding a row shifts the values inside this column too.
        parts.push(Section {
            key: (3 + column, 0, 0),
            offset: start,
            bytes: bytes.get(start..ids_end)?,
            rows: None,
            name: name_bytes,
        });
        // Keep one descriptor per column, not per row. Unchanged row lists compare as a single
        // byte slice; changed lists are merged only when an entity actually entered or left.
        parts.push(Section {
            key: (3 + column, 1, 0),
            offset: ids_end,
            bytes: bytes.get(ids_end..end)?,
            rows: Some(RowValues { ids: bytes.get(ids..ids_end)?.as_chunks::<8>().0, size }),
            name: &[],
        });
        cursor = end;
    }
    if cursor != bytes.len() {
        return None;
    }
    Some(parts)
}
