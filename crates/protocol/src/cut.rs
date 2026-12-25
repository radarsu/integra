//! A snapshot with where its sections are ([`Cut`]).
use std::ops::Range;

use integra_kernel::SectionMark;


/// How a canonical snapshot starts (the kernel's format 1), and the bytes of its header.
const MAGIC: &[u8; 8] = b"INTG\x01\0\0\0";
pub(crate) const HEADER: usize = 34;

/// A snapshot as a state carries it (`integra_kernel::Snapshot` bytes: a client's view of its
/// world, as it was cut), with where its sections are: what a [`crate::StateEncoder`] encodes,
/// and keeps (shared, never copied) for the states after it to reference.
#[derive(Debug)]
pub struct Cut {
    pub(crate) snapshot: Vec<u8>,
    /// Its list of entities, then each of its columns: where each ends and its token (0: not
    /// known). `None`: not a canonical snapshot, never a baseline and never a delta.
    pub(crate) marks: Option<Vec<SectionMark>>,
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
                let name = Column::at(&self.snapshot, span(marks, column).start).map_or(&[][..], |c| c.name());
                String::from_utf8_lossy(name).into_owned()
            })
            .collect()
    }
}

/// Whether two sections are known to hold the same bytes.
pub(crate) fn same(a: SectionMark, b: SectionMark) -> bool {
    a.token != 0 && a.token == b.token
}

/// Where column `column` is in the snapshot `marks` are of.
pub(crate) fn span(marks: &[SectionMark], column: usize) -> Range<usize> {
    let start = if column == 0 { marks[0].end + 4 } else { marks[column].end };
    start..marks[column + 1].end
}

pub(crate) fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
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
/// them. What is none, or damaged, has no sections, and goes whole.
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
#[derive(Clone, Copy)]
pub(crate) struct Column<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) start: usize,
    pub(crate) values: usize,
    pub(crate) end: usize,
    pub(crate) size: usize,
    ids: &'a [[u8; 8]],
}

impl<'a> Column<'a> {
    /// The column that starts at `start` of `bytes`, if all of it is there.
    pub(crate) fn at(bytes: &'a [u8], start: usize) -> Option<Column<'a>> {
        let named = start.checked_add(2)?;
        let name = u16::from_le_bytes(bytes.get(start..named)?.try_into().ok()?) as usize;
        let size = u32_at(bytes, named + name + 4)?;
        let count = u32_at(bytes, named + name + 8)?;
        let ids = named + name + 12;
        let values = ids.checked_add(count.checked_mul(8)?)?;
        let end = values.checked_add(count.checked_mul(size)?)?;
        bytes.get(values..end)?;
        Some(Column { bytes, start, values, end, size, ids: bytes.get(ids..values)?.as_chunks::<8>().0 })
    }

    /// Its name's length, name, version and values' size: what is before the count of its rows.
    pub(crate) fn head(&self) -> &'a [u8] {
        &self.bytes[self.start..self.values - self.ids.len() * 8 - 4]
    }

    pub(crate) fn name(&self) -> &'a [u8] {
        let head = self.head();
        &head[2..head.len() - 8]
    }

    pub(crate) fn count(&self) -> usize {
        self.ids.len()
    }

    /// The ids of its rows, as they lie.
    pub(crate) fn ids(&self) -> &'a [[u8; 8]] {
        self.ids
    }

    /// The entity of row `row`.
    pub(crate) fn id(&self, row: usize) -> u64 {
        u64::from_le_bytes(self.ids[row])
    }

    /// The values of `rows`.
    pub(crate) fn rows(&self, rows: Range<usize>) -> &'a [u8] {
        &self.bytes[self.values + rows.start * self.size..self.values + rows.end * self.size]
    }

    pub(crate) fn row(&self, row: usize) -> &'a [u8] {
        self.rows(row..row + 1)
    }
}
