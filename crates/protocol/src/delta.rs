//! What changed between two snapshots, as numbers rather than bytes.
//!
//! A state goes as what its fields became since one the client holds: which columns changed, which
//! rows of them, which 32-bit words of those rows, and by how much each, as a whole number (for a
//! float, how many floats it moved past). Every one of these is a decision an adaptive coder
//! ([`crate::coder`]) writes in what it is worth, by what the same field did before ([`Learned`]):
//! a word that never changes costs next to nothing, one that moves a little each tick the size of
//! its moves. Nothing is lost, and nothing of the other state survives unsaid.
//!
//! This is the layout-aware delta of Quake III and Source (unchanged fields cost a bit, against a
//! baseline the client acknowledged) with the entropy coding of LZMA and CABAC (binary decisions,
//! each in its own adaptive context; a number as its length, coded, then its low bits as they
//! are) in place of fixed widths. Over the bytes a general compressor sees it wins by knowing the
//! fields: half of what LZ4 left of the same states (`bench/optimizations/polish-state.md`).
//!
//! In order: the header's tick and next id; the entities gone and come; then each column, whether
//! it changed, and if it did, which rows of entities both have went or came, and the rows: a flag
//! for each sixteen, one for each row, one for each eight words of a long row, one for each word.
//!
//! **What a snapshot's maker knows is not found out again.** A snapshot comes as a [`Cut`]: its
//! bytes, where its list of entities and each of its columns end, and for each, when its maker
//! knows it (`integra_kernel::ViewCache::take_marks`: a client's view keeps every column the tick did
//! not touch), a token for the bytes it holds. Two sections with the same token hold the same
//! bytes, so one is written as unchanged without reading either; only the sections whose tokens
//! differ, or are not known (0), are read. Whichever snapshot the client holds will do as the
//! other side (the last one sent, an older one it acknowledged, one whole states were dropped
//! since): a token says which bytes, not since when. What is written is the same either way.
use std::sync::Arc;

use crate::coder::{HALF, Reader, Writer};
use crate::cut::{Column, Cut, HEADER, same, span, u32_at};
use crate::weights::Weights;
use crate::{DecodeError, MAX_SNAPSHOT_BYTES};

/// The contexts of one word of a row: whether it changed, by whether the word before it did; which
/// way; then the first three decisions of how far.
const WORD: usize = 2 + 1 + TOPS;
const TOPS: usize = 7;
/// Those of the last two decisions of how far, which the words of a column share.
const LOWS: usize = 24;

/// The contexts all columns share: the header's words, whether the entities are others, whether
/// the first to come is older than all there were, and the numbers which rows went and came by.
/// After them one for each column: whether it changed.
const HEAD: usize = 0;
const HEAD_LOW: usize = HEAD + HEAD_WORDS * WORD;
const ENTITIES: usize = HEAD_LOW + LOWS;
const OLDER: usize = ENTITIES + 1;
const NUMBERS: usize = OLDER + 1;
const NUMBER: usize = 64;
const CHANGED: usize = NUMBERS + 9 * NUMBER;
/// The words of the header a delta says: the tick and the next id. The rest is as it was.
const HEAD_WORDS: usize = 4;
const HEAD_FROM: usize = HEADER - HEAD_WORDS * 4;

/// The numbers of [`NUMBERS`]: how many entities went, how many stayed before each that did; how
/// many came, and how far their ids are apart (the first's from the last there was); the same of a
/// column's rows, those that came by their entities' places in the list.
const ENTITIES_GONE: usize = 0;
const ENTITY_GONE: usize = 1;
const ENTITIES_CAME: usize = 2;
const FIRST_CAME: usize = 3;
const ENTITY_CAME: usize = 4;
const ROWS_GONE: usize = 5;
const ROW_GONE: usize = 6;
const ROWS_CAME: usize = 7;
const ROW_CAME: usize = 8;

/// The contexts of a column: whether other entities have it; whether any of sixteen rows changed;
/// whether a row did, by whether the one before it did; those of a row that came (coded against
/// zeros, all its words alike); what the words of its rows share; then each word's, and whether any
/// of each eight changed.
const ROWS: usize = 0;
const GROUP: usize = 1;
const ROW: usize = 2;
const CAME: Contexts = Contexts { words: 5, word: 0, low: 5 + WORD, blocks: 4, block: 0 };
const LOW: usize = CAME.low + LOWS;
const WORDS: usize = LOW + LOWS;
/// How many rows one flag says are all unchanged, in a column of more.
const GROUP_ROWS: usize = 16;
/// How many words, in a row of more than [`LONG`].
const BLOCK: usize = 8;
const LONG: usize = 12;

/// Where the contexts of a row's words are among its column's.
#[derive(Clone, Copy)]
struct Contexts {
    words: usize,
    /// From one word's to the next's, and from one block's to the next's.
    word: usize,
    low: usize,
    blocks: usize,
    block: usize,
}

/// The contexts of a row both states have, of `size` bytes.
fn stayed(size: usize) -> Contexts {
    Contexts { words: WORDS, word: WORD, low: LOW, blocks: WORDS + size.div_ceil(4) * WORD, block: 1 }
}

/// How the fields changed up to one state: the contexts its delta left, which those of the
/// states coded against it begin with. Both ends keep it with the state. A state that goes whole
/// begins anew. States share the columns that did not change between them.
#[derive(Clone, Default)]
pub(crate) struct Learned {
    shared: Vec<u16>,
    columns: Vec<Option<Arc<[u16]>>>,
}

impl Learned {
    /// Ready for snapshots of `columns` columns.
    fn fit(&mut self, columns: usize) {
        self.shared.resize(CHANGED + columns, HALF);
        self.columns.resize(columns, None);
    }
}

/// The contexts of a column whose values are of `size` bytes, to learn from.
fn learning(contexts: &mut Option<Arc<[u16]>>, size: usize) -> &mut [u16] {
    let words = size.div_ceil(4);
    let blocks = if words > LONG { words.div_ceil(BLOCK) } else { 0 };
    Arc::make_mut(contexts.get_or_insert_with(|| Arc::from(vec![HALF; WORDS + words * WORD + blocks])))
}

/// Word `word` of a row; past the row's end, zeros.
#[inline(always)]
fn word_at(row: &[u8], word: usize) -> u32 {
    match row.get(word * 4..word * 4 + 4) {
        Some(bytes) => u32::from_le_bytes(bytes.try_into().expect("four bytes")),
        None => row[word * 4..].iter().rev().fold(0, |n, &byte| n << 8 | u32::from(byte)),
    }
}

/// The row that came, in [`Rows::of`].
const NEW: u32 = u32::MAX;

/// Which rows a column has, of those it had.
#[derive(Default)]
struct Rows {
    /// The ids of the entities that went.
    entities_gone: Vec<u64>,
    /// The rows it had of entities still there.
    stayed: Vec<u32>,
    /// Those of `stayed` that went, by their places in it.
    gone: Vec<u64>,
    /// The ones that came, by their entities' places in the list.
    came: Vec<u64>,
    /// Each of its rows as it was the row numbered so, or [`NEW`].
    of: Vec<u32>,
}

impl Rows {
    /// Find the rows of `a` whose entities are still there.
    fn stay(&mut self, a: &Column<'_>) {
        let mut gone = self.entities_gone.iter().copied().peekable();
        self.stayed.clear();
        self.stayed.extend((0..a.count() as u32).filter(|&row| {
            let id = a.id(row as usize);
            while gone.next_if(|&gone| gone < id).is_some() {}
            gone.peek() != Some(&id)
        }));
    }
}

/// The delta of one state as it is written, in storage kept for the next.
#[derive(Default)]
pub(crate) struct Delta {
    pub(crate) coded: Vec<u8>,
    rows: Rows,
    entities_came: Vec<u64>,
    zeros: Vec<u8>,
}

impl Delta {
    /// Make [`Delta::coded`] what `snapshot` is besides `previous`, coded as `learned` says, which
    /// learns from it. `false`: these two have no delta (they are not two snapshots of one world), and
    /// what was learned is of no use.
    pub(crate) fn encode(
        &mut self,
        previous: &Cut,
        snapshot: &Cut,
        learned: &mut Learned,
        weights: Option<&mut Weights>,
    ) -> bool {
        self.coded.clear();
        let mut coded = std::mem::take(&mut self.coded);
        let made = self.write(previous, snapshot, learned, Writer::new(&mut coded), weights).is_some();
        self.coded = coded;
        made
    }

    fn write(
        &mut self,
        previous: &Cut,
        cut: &Cut,
        learned: &mut Learned,
        mut coder: Writer<'_>,
        mut weights: Option<&mut Weights>,
    ) -> Option<()> {
        let (old, new) = (&previous.snapshot[..], &cut.snapshot[..]);
        let (was, now) = (previous.marks.as_ref()?, cut.marks.as_ref()?);
        if was.len() != now.len() || old[..HEAD_FROM] != new[..HEAD_FROM] {
            return None;
        }
        let columns = now.len() - 1;
        learned.fit(columns);
        let Learned { shared, columns: contexts } = learned;
        if let Some(weights) = weights.as_deref_mut() {
            weights.start(cut);
        }

        for word in 0..HEAD_WORDS {
            let (was, is) = (word_at(&old[HEAD_FROM..HEADER], word), word_at(&new[HEAD_FROM..HEADER], word));
            coder.bit(&mut shared[HEAD + word * WORD], is != was);
            if is != was {
                put_change(&mut coder, shared, HEAD + word * WORD + 2, HEAD_LOW, was, is);
            }
        }

        let (old_entities, new_entities) =
            (old[HEADER + 4..was[0].end].as_chunks::<8>().0, new[HEADER + 4..now[0].end].as_chunks::<8>().0);
        let known = same(was[0], now[0]);
        self.rows.entities_gone.clear();
        self.entities_came.clear();
        let others = !known && old_entities != new_entities;
        coder.bit(&mut shared[ENTITIES], others);
        if others {
            self.put_entities(&mut coder, shared, old_entities, new_entities)?;
        }
        if let (true, Some(weights)) = (known, weights.as_deref_mut()) {
            weights.unread += now[0].end - HEADER;
        }

        for column in 0..columns {
            let (here, there) = (span(was, column), span(now, column));
            let known = same(was[column + 1], now[column + 1]);
            debug_assert!(!known || old[here.clone()] == new[there.clone()], "one token, two columns");
            let changed = !known && old[here.clone()] != new[there.clone()];
            coder.bit(&mut shared[CHANGED + column], changed);
            if let (true, Some(weights)) = (known, weights.as_deref_mut()) {
                weights.unread += there.len();
            }
            if changed {
                let before = weights.is_some().then(|| coder.told());
                let a = Column::at(old, here.start).filter(|a| a.end == here.end)?;
                let b = Column::at(new, there.start).filter(|b| b.end == there.end)?;
                if a.head() != b.head() {
                    return None;
                }
                let contexts = learning(&mut contexts[column], b.size);
                self.put_rows(&mut coder, contexts, shared, &a, &b, new_entities)?;
                self.put_values(&mut coder, contexts, &a, &b, weights.as_deref_mut());
                if let (Some(weights), Some(before)) = (weights.as_deref_mut(), before) {
                    weights.columns[column].payload = coder.told() - before;
                }
            }
        }
        if let Some(weights) = weights {
            weights.other = coder.told() - weights.columns.iter().map(|c| c.payload).sum::<f64>();
        }
        coder.finish();
        Some(())
    }

    /// Which entities went and which came. Both lists ascend, or there is no delta.
    fn put_entities(
        &mut self,
        coder: &mut Writer<'_>,
        shared: &mut [u16],
        old: &[[u8; 8]],
        new: &[[u8; 8]],
    ) -> Option<()> {
        let (gone, gone_ids, came) = (&mut self.rows.gone, &mut self.rows.entities_gone, &mut self.entities_came);
        gone.clear();
        let (mut i, mut last) = (0, None);
        let old_id = |i: usize| old.get(i).map(|id| u64::from_le_bytes(*id));
        for id in new.iter().map(|id| u64::from_le_bytes(*id)) {
            if last >= Some(id) {
                return None;
            }
            last = Some(id);
            while let Some(old) = old_id(i).filter(|&old| old < id) {
                gone.push(i as u64);
                gone_ids.push(old);
                i += 1;
            }
            if old_id(i) == Some(id) {
                i += 1;
            } else {
                came.push(id);
            }
        }
        gone.extend(i as u64..old.len() as u64);
        gone_ids.extend((i..old.len()).filter_map(old_id));
        if !old.is_sorted_by_key(|id| u64::from_le_bytes(*id)) {
            return None;
        }
        put_places(coder, shared, ENTITIES_GONE, ENTITY_GONE, gone);
        put_number(coder, shared, ENTITIES_CAME, came.len() as u64);
        let Some((&first, rest)) = came.split_first() else { return Some(()) };
        let newest = old.last().map_or(0, |id| u64::from_le_bytes(*id));
        let away = first.abs_diff(newest);
        if away >> (NUMBER - 1) != 0 || came.last()? - first >> (NUMBER - 1) != 0 {
            return None;
        }
        coder.bit(&mut shared[OLDER], first < newest);
        put_number(coder, shared, FIRST_CAME, away);
        let mut before = first;
        for &id in rest {
            put_number(coder, shared, ENTITY_CAME, id - before - 1);
            before = id;
        }
        Some(())
    }

    /// Which rows of `a` are gone from `b` though their entities are not, and which of `b` came;
    /// [`Rows::of`] is each of `b`'s.
    fn put_rows(
        &mut self,
        coder: &mut Writer<'_>,
        contexts: &mut [u16],
        shared: &mut [u16],
        a: &Column<'_>,
        b: &Column<'_>,
        entities: &[[u8; 8]],
    ) -> Option<()> {
        self.rows.of.clear();
        if self.rows.entities_gone.is_empty() && a.ids() == b.ids() {
            self.rows.of.extend(0..b.count() as u32);
            coder.bit(&mut contexts[ROWS], false);
            return Some(());
        }
        let ascends = |ids: &[[u8; 8]]| ids.windows(2).all(|two| u64::from_le_bytes(two[0]) < u64::from_le_bytes(two[1]));
        if !ascends(a.ids()) || !ascends(b.ids()) {
            return None;
        }
        self.rows.stay(a);
        let Rows { stayed, gone, came, of, .. } = &mut self.rows;
        gone.clear();
        came.clear();
        // Where in `entities` the next that came is looked for.
        let (mut next, mut place) = (0, 0);
        for row in 0..b.count() {
            let id = b.id(row);
            while stayed.get(next).is_some_and(|&was| a.id(was as usize) < id) {
                gone.push(next as u64);
                next += 1;
            }
            match stayed.get(next) {
                Some(&was) if a.id(was as usize) == id => {
                    of.push(was);
                    next += 1;
                }
                _ => {
                    place += entities[place..].binary_search_by_key(&id, |id| u64::from_le_bytes(*id)).ok()?;
                    came.push(place as u64);
                    of.push(NEW);
                    place += 1;
                }
            }
        }
        gone.extend(next as u64..stayed.len() as u64);
        let others = !gone.is_empty() || !came.is_empty();
        coder.bit(&mut contexts[ROWS], others);
        if others {
            put_places(coder, shared, ROWS_GONE, ROW_GONE, gone);
            put_places(coder, shared, ROWS_CAME, ROW_CAME, came);
        }
        Some(())
    }

    /// The values of `b`, against those of `a`.
    fn put_values(
        &mut self,
        coder: &mut Writer<'_>,
        contexts: &mut [u16],
        a: &Column<'_>,
        b: &Column<'_>,
        mut weights: Option<&mut Weights>,
    ) {
        if b.size == 0 {
            return;
        }
        if self.zeros.len() < b.size {
            self.zeros.resize(b.size, 0);
        }
        let (stay, zeros) = (stayed(b.size), &self.zeros[..b.size]);
        let grouped = b.count() > GROUP_ROWS;
        let mut before = 0;
        for (group, of) in self.rows.of.chunks(GROUP_ROWS).enumerate() {
            let first = group * GROUP_ROWS;
            let changed = changes(a, b, first, of);
            let told = !grouped || of.iter().all(|&was| was == NEW) || {
                coder.bit(&mut contexts[GROUP], changed != 0);
                changed != 0
            };
            for (i, &was) in of.iter().enumerate() {
                let start = weights.as_ref().filter(|w| w.by_entity).map(|_| coder.told());
                if was == NEW {
                    put_row(coder, contexts, CAME, zeros, b.row(first + i));
                } else if told {
                    let changed = changed >> i & 1 != 0;
                    coder.bit(&mut contexts[ROW + before], changed);
                    before = usize::from(changed);
                    if !changed {
                        continue;
                    }
                    put_row(coder, contexts, stay, a.row(was as usize), b.row(first + i));
                } else {
                    continue;
                }
                if let (Some(weights), Some(start)) = (weights.as_deref_mut(), start) {
                    *weights.entities.entry(b.id(first + i)).or_default() += coder.told() - start;
                }
            }
        }
    }
}

/// Which of the rows of `b` from `first` on, each as it was in `a` the row `of` says, are not what
/// they were: a bit each.
fn changes(a: &Column<'_>, b: &Column<'_>, first: usize, of: &[u32]) -> u32 {
    // Rows that lay side by side are compared as one, as most are as they were.
    let run = of[0] != NEW && of.iter().zip(of[0]..).all(|(&was, next)| was == next);
    if run && a.rows(of[0] as usize..of[0] as usize + of.len()) == b.rows(first..first + of.len()) {
        return 0;
    }
    let differs = |(i, &was): (usize, &u32)| was != NEW && a.row(was as usize) != b.row(first + i);
    of.iter().enumerate().fold(0, |changed, row| changed | u32::from(differs(row)) << row.0)
}

/// `value`, below 2^63, as its length and the bits below its first.
fn put_number(coder: &mut Writer<'_>, shared: &mut [u16], kind: usize, value: u64) {
    let tree = &mut shared[NUMBERS + kind * NUMBER..][..NUMBER];
    let length = u64::BITS - value.leading_zeros();
    let mut node = 1;
    for bit in (0..6).rev() {
        let yes = length >> bit & 1;
        coder.bit(&mut tree[node], yes != 0);
        node = node * 2 + yes as usize;
    }
    let mut below = length.saturating_sub(1);
    if below > 32 {
        below -= 32;
        coder.raw((value >> 32) as u32 & ((1 << below) - 1), below);
        below = 32;
    }
    if below > 0 {
        coder.raw((value & ((1 << below) - 1)) as u32, below);
    }
}

/// How many places `places` (ascending) are, and how many are passed over before each.
fn put_places(coder: &mut Writer<'_>, shared: &mut [u16], count: usize, each: usize, places: &[u64]) {
    put_number(coder, shared, count, places.len() as u64);
    let mut next = 0;
    for &place in places {
        put_number(coder, shared, each, place - next);
        next = place + 1;
    }
}

fn put_row(coder: &mut Writer<'_>, contexts: &mut [u16], at: Contexts, old: &[u8], new: &[u8]) {
    let words = new.len().div_ceil(4);
    let mut before = 0;
    for (block, from) in (0..words).step_by(BLOCK).enumerate() {
        let to = words.min(from + BLOCK);
        if words > LONG {
            let bytes = from * 4..new.len().min(to * 4);
            let changed = old[bytes.clone()] != new[bytes];
            coder.bit(&mut contexts[at.blocks + block * at.block], changed);
            if !changed {
                continue;
            }
        }
        for word in from..to {
            let (was, is) = (word_at(old, word), word_at(new, word));
            let here = at.words + word * at.word;
            coder.bit(&mut contexts[here + before], is != was);
            before = usize::from(is != was);
            if is != was {
                put_change(coder, contexts, here + 2, at.low, was, is);
            }
        }
    }
}

/// How far `is` is from `was`, which it is not: which way, how long the distance is, and what is
/// below its first bit. `here`: the contexts of the way and of the length's first decisions.
#[inline(always)]
fn put_change(coder: &mut Writer<'_>, contexts: &mut [u16], here: usize, low: usize, was: u32, is: u32) {
    let by = is.wrapping_sub(was) as i32;
    let far = by.unsigned_abs();
    coder.bit(&mut contexts[here], by < 0);
    let below = far.ilog2();
    let mut node = 1;
    for bit in (0..5).rev() {
        let yes = below >> bit & 1;
        let context = if node <= TOPS { here + node } else { low + node - TOPS - 1 };
        coder.bit(&mut contexts[context], yes != 0);
        node = node * 2 + yes as usize;
    }
    if below > 0 {
        coder.raw(far & ((1 << below) - 1), below);
    }
}

/// The snapshot `coded` says, which was coded against `previous` as `learned` was then, and learns
/// from it.
pub(crate) fn decode(previous: &[u8], coded: &[u8], learned: &mut Learned) -> Result<Vec<u8>, DecodeError> {
    let mut coder = Reader::new(coded);
    let mut rows = Rows::default();
    let old_end = HEADER + 4 + 8 * u32_at(previous, HEADER).ok_or_else(baseline)?;
    let columns = u32_at(previous, old_end).ok_or_else(baseline)?;
    if columns > previous.len() {
        return Err(baseline());
    }
    learned.fit(columns);
    let Learned { shared, columns: contexts } = learned;
    let mut out = Vec::with_capacity(previous.len() + 256);
    out.extend_from_slice(&previous[..HEAD_FROM]);
    for word in 0..HEAD_WORDS {
        let mut is = word_at(&previous[HEAD_FROM..HEADER], word);
        if coder.bit(&mut shared[HEAD + word * WORD]) {
            is = take_change(&mut coder, shared, HEAD + word * WORD + 2, HEAD_LOW, is);
        }
        out.extend_from_slice(&is.to_le_bytes());
    }

    if coder.bit(&mut shared[ENTITIES]) {
        let old = previous[HEADER + 4..old_end].as_chunks::<8>().0;
        take_entities(&mut coder, shared, old, &mut rows, &mut out)?;
    } else {
        out.extend_from_slice(&previous[HEADER..old_end]);
    }
    let entities = HEADER + 4..out.len();
    out.extend_from_slice(&(columns as u32).to_le_bytes());

    let mut at = old_end + 4;
    for column in 0..columns {
        let a = Column::at(previous, at).ok_or_else(baseline)?;
        at = a.end;
        if !coder.bit(&mut shared[CHANGED + column]) {
            room(&out, a.end - a.start)?;
            out.extend_from_slice(&previous[a.start..a.end]);
            continue;
        }
        let contexts = learning(&mut contexts[column], a.size);
        out.extend_from_slice(a.head());
        take_rows(&mut coder, contexts, shared, &a, entities.clone(), &mut rows, &mut out)?;
        take_values(&mut coder, contexts, &a, &rows.of, &mut out);
    }
    if !coder.finished() {
        return Err(bad("a delta goes on past its state"));
    }
    Ok(out)
}

/// The entities of the new list, written to `out` with their count.
fn take_entities(
    coder: &mut Reader<'_>,
    shared: &mut [u16],
    old: &[[u8; 8]],
    rows: &mut Rows,
    out: &mut Vec<u8>,
) -> Result<(), DecodeError> {
    take_places(coder, shared, ENTITIES_GONE, ENTITY_GONE, old.len(), &mut rows.gone)?;
    let old_id = |place: u64| u64::from_le_bytes(old[place as usize]);
    rows.entities_gone.extend(rows.gone.iter().map(|&place| old_id(place)));
    let count = take_number(coder, shared, ENTITIES_CAME)?;
    let total = (old.len() - rows.gone.len()) as u64 + count;
    if total > MAX_SNAPSHOT_BYTES as u64 / 8 {
        return Err(bad("snapshot too large"));
    }
    rows.came.clear();
    if count > 0 {
        let newest = old.last().map_or(0, |id| u64::from_le_bytes(*id));
        let older = coder.bit(&mut shared[OLDER]);
        let away = take_number(coder, shared, FIRST_CAME)?;
        let mut id = if older { newest.checked_sub(away) } else { newest.checked_add(away) };
        for i in 0..count {
            if i > 0 {
                let apart = take_number(coder, shared, ENTITY_CAME)?;
                id = id.and_then(|id| id.checked_add(apart)?.checked_add(1));
            }
            rows.came.push(id.ok_or_else(|| bad("an entity past the last id"))?);
        }
    }
    out.extend_from_slice(&(total as u32).to_le_bytes());
    let (mut gone, mut came) = (rows.gone.iter().peekable(), rows.came.iter().copied().peekable());
    for (place, id) in old.iter().enumerate() {
        if gone.next_if_eq(&&(place as u64)).is_some() {
            continue;
        }
        while let Some(new) = came.next_if(|&new| new < u64::from_le_bytes(*id)) {
            out.extend_from_slice(&new.to_le_bytes());
        }
        out.extend_from_slice(id);
    }
    came.for_each(|new| out.extend_from_slice(&new.to_le_bytes()));
    Ok(())
}

/// The rows of a column that was `a`: their count and ids written to `out`, and what each was to
/// [`Rows::of`]. `entities`: where the new list of entities is in `out`.
fn take_rows(
    coder: &mut Reader<'_>,
    contexts: &mut [u16],
    shared: &mut [u16],
    a: &Column<'_>,
    entities: std::ops::Range<usize>,
    rows: &mut Rows,
    out: &mut Vec<u8>,
) -> Result<(), DecodeError> {
    rows.stay(a);
    rows.of.clear();
    if coder.bit(&mut contexts[ROWS]) {
        take_places(coder, shared, ROWS_GONE, ROW_GONE, rows.stayed.len(), &mut rows.gone)?;
        take_places(coder, shared, ROWS_CAME, ROW_CAME, entities.len() / 8, &mut rows.came)?;
        let count = rows.stayed.len() - rows.gone.len() + rows.came.len();
        room(out, 4 + count * (8 + a.size))?;
        out.extend_from_slice(&(count as u32).to_le_bytes());
        let (mut gone, mut came) = (rows.gone.iter().peekable(), rows.came.iter().peekable());
        let id_at = |out: &[u8], place: u64| -> [u8; 8] {
            let at = entities.start + place as usize * 8;
            out[at..at + 8].try_into().expect("eight bytes")
        };
        for (place, &was) in rows.stayed.iter().enumerate() {
            if gone.next_if_eq(&&(place as u64)).is_some() {
                continue;
            }
            let id = a.id(was as usize);
            while let Some(new) = came.next_if(|&&new| u64::from_le_bytes(id_at(out, new)) < id) {
                let new = id_at(out, *new);
                out.extend_from_slice(&new);
                rows.of.push(NEW);
            }
            out.extend_from_slice(&id.to_le_bytes());
            rows.of.push(was);
        }
        for &new in came {
            let new = id_at(out, new);
            out.extend_from_slice(&new);
            rows.of.push(NEW);
        }
    } else {
        rows.of.extend(&rows.stayed);
        room(out, 4 + rows.of.len() * (8 + a.size))?;
        out.extend_from_slice(&(rows.of.len() as u32).to_le_bytes());
        for &was in &rows.of {
            out.extend_from_slice(&a.ids()[was as usize]);
        }
    }
    Ok(())
}

/// The values of a column that was `a`, each row the one `of` says it was.
fn take_values(coder: &mut Reader<'_>, contexts: &mut [u16], a: &Column<'_>, of: &[u32], out: &mut Vec<u8>) {
    if a.size == 0 {
        return;
    }
    let stay = stayed(a.size);
    let grouped = of.len() > GROUP_ROWS;
    let mut before = 0;
    for of in of.chunks(GROUP_ROWS) {
        let told = !grouped || of.iter().all(|&was| was == NEW) || coder.bit(&mut contexts[GROUP]);
        for &was in of {
            let row = out.len();
            if was == NEW {
                out.resize(row + a.size, 0);
                take_row(coder, contexts, CAME, &mut out[row..]);
                continue;
            }
            out.extend_from_slice(a.row(was as usize));
            if told {
                let changed = coder.bit(&mut contexts[ROW + before]);
                before = usize::from(changed);
                if changed {
                    take_row(coder, contexts, stay, &mut out[row..]);
                }
            }
        }
    }
}

/// Make `row`, as it was, what it is.
fn take_row(coder: &mut Reader<'_>, contexts: &mut [u16], at: Contexts, row: &mut [u8]) {
    let words = row.len().div_ceil(4);
    let mut before = 0;
    for (block, from) in (0..words).step_by(BLOCK).enumerate() {
        if words > LONG && !coder.bit(&mut contexts[at.blocks + block * at.block]) {
            continue;
        }
        for word in from..words.min(from + BLOCK) {
            let here = at.words + word * at.word;
            let changed = coder.bit(&mut contexts[here + before]);
            before = usize::from(changed);
            if changed {
                let is = take_change(coder, contexts, here + 2, at.low, word_at(row, word)).to_le_bytes();
                let bytes = word * 4..row.len().min(word * 4 + 4);
                let length = bytes.len();
                row[bytes].copy_from_slice(&is[..length]);
            }
        }
    }
}

#[inline(always)]
fn take_change(coder: &mut Reader<'_>, contexts: &mut [u16], here: usize, low: usize, was: u32) -> u32 {
    let back = coder.bit(&mut contexts[here]);
    let mut node = 1;
    for _ in 0..5 {
        let context = if node <= TOPS { here + node } else { low + node - TOPS - 1 };
        node = node * 2 + usize::from(coder.bit(&mut contexts[context]));
    }
    let below = node as u32 - 32;
    let far = 1 << below | if below > 0 { coder.raw(below) } else { 0 };
    if back { was.wrapping_sub(far) } else { was.wrapping_add(far) }
}

fn take_number(coder: &mut Reader<'_>, shared: &mut [u16], kind: usize) -> Result<u64, DecodeError> {
    let tree = &mut shared[NUMBERS + kind * NUMBER..][..NUMBER];
    let mut node = 1;
    for _ in 0..6 {
        node = node * 2 + usize::from(coder.bit(&mut tree[node]));
    }
    let length = node as u32 - NUMBER as u32;
    if length == 0 {
        return Ok(0);
    }
    let (mut value, mut below) = (1u64, length - 1);
    if below > 32 {
        value = value << (below - 32) | u64::from(coder.raw(below - 32));
        below = 32;
    }
    if below > 0 {
        value = value << below | u64::from(coder.raw(below));
    }
    Ok(value)
}

/// Places a [`put_places`] wrote, all below `limit`.
fn take_places(
    coder: &mut Reader<'_>,
    shared: &mut [u16],
    count: usize,
    each: usize,
    limit: usize,
    places: &mut Vec<u64>,
) -> Result<(), DecodeError> {
    places.clear();
    let mut next = 0;
    for _ in 0..take_number(coder, shared, count)? {
        let place = take_number(coder, shared, each)?.saturating_add(next);
        if place >= limit as u64 {
            return Err(bad("a delta names a row there is not"));
        }
        places.push(place);
        next = place + 1;
    }
    Ok(())
}

/// Whether `bytes` more keep a snapshot within its limit.
fn room(out: &[u8], bytes: usize) -> Result<(), DecodeError> {
    if bytes > MAX_SNAPSHOT_BYTES.saturating_sub(out.len()) { Err(bad("snapshot too large")) } else { Ok(()) }
}

fn baseline() -> DecodeError {
    bad("a delta against what is no snapshot")
}

fn bad(reason: &str) -> DecodeError {
    DecodeError(reason.into())
}
