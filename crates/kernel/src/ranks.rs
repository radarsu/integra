//! Where the rows of sorted ids are, found without a search: a rank directory over a bitmap of the ids.
//!
//! 64 neighbouring ids share a [`Word`]: a bit for each there is, and how many rows are before them all. The row of
//! an id is that count and the bits before its own (Jacobson's rank, 1989, with the counts beside the bits, as Vigna's
//! rank9 has them), so a lookup is one load, a bit test and a population count, and the rows two columns both hold
//! come out of an `and` of their words.

use crate::EntityId;

/// Which of 64 ids in a row there are, and how many rows are before theirs.
#[derive(Clone, Copy)]
pub(crate) struct Word {
    pub(crate) held: u64,
    pub(crate) before: u64,
}

impl Word {
    /// The row of `bit`, if it is held.
    #[inline(always)]
    pub(crate) fn row(self, bit: u64) -> usize {
        (self.before + u64::from((self.held & (bit - 1)).count_ones())) as usize
    }
}

/// `len` words from place `from` on: those of the ids from `base * 64` on.
#[derive(Clone, Copy)]
struct Span {
    base: u64,
    from: usize,
    len: usize,
}

/// The words of a sorted list of ids, in spans of ids near each other: at most two words more than there are ids, so
/// that ids another partition gave out cost no more than those near by.
#[derive(Clone)]
pub(crate) struct Ranks {
    words: Vec<Word>,
    spans: Vec<Span>,
    /// The number of the first word (its ids over 64), and how many words the first span has: where most ids are found.
    base: u64,
    near: usize,
    /// The number of the last word ([`NO_WORD`]: none), which most ids that come are in.
    last: u64,
    /// How many words there were when they were last all found anew.
    ranked: usize,
}

/// The number of no word: an id over 64 is less.
const NO_WORD: u64 = u64::MAX;

impl Default for Ranks {
    fn default() -> Self {
        Ranks { words: Vec::new(), spans: Vec::new(), base: 0, near: 0, last: NO_WORD, ranked: 0 }
    }
}

impl Ranks {
    /// Those of `ids`, in the storage already here.
    pub(crate) fn rank(&mut self, ids: &[EntityId]) {
        self.clear();
        let mut row = 0;
        while row < ids.len() {
            let number = ids[row].0 / 64;
            let (mut held, before) = (0, row);
            while row < ids.len() && ids[row].0 / 64 == number {
                held |= 1 << (ids[row].0 % 64);
                row += 1;
            }
            self.hold(number, held, before);
        }
        self.ranked = self.words.len();
    }

    pub(crate) fn clear(&mut self) {
        self.words.clear();
        self.spans.clear();
        (self.near, self.last) = (0, NO_WORD);
    }

    /// Make this what `from` is, in the storage already here.
    pub(crate) fn copy_from(&mut self, from: &Ranks) {
        self.words.clone_from(&from.words);
        self.spans.clone_from(&from.spans);
        (self.base, self.near, self.last, self.ranked) = (from.base, from.near, from.last, from.ranked);
    }

    /// The words of the first span, the first of them that of the ids from 64 times this number on.
    pub(crate) fn near(&self) -> (&[Word], u64) {
        (&self.words[..self.near], self.base)
    }

    /// The row of `id`.
    #[inline(always)]
    pub(crate) fn row(&self, id: EntityId) -> Option<usize> {
        let at = (id.0 / 64).wrapping_sub(self.base);
        let word = if at < self.near as u64 { self.words[at as usize] } else { *self.beyond(id)? };
        let bit = 1 << (id.0 % 64);
        (word.held & bit != 0).then(|| word.row(bit))
    }

    /// How many rows are before `id`'s, or before where it would be.
    pub(crate) fn before(&self, id: EntityId) -> usize {
        let number = id.0 / 64;
        let spans = self.spans.partition_point(|span| span.base <= number);
        let Some(span) = spans.checked_sub(1).map(|at| self.spans[at]) else { return 0 };
        let at = number - span.base;
        let past = at >= span.len as u64;
        let word = self.words[span.from + if past { span.len - 1 } else { at as usize }];
        let bits = if past { word.held } else { word.held & ((1 << (id.0 % 64)) - 1) };
        word.before as usize + bits.count_ones() as usize
    }

    /// The word `id` is in, beyond the first span.
    #[inline(never)]
    fn beyond(&self, id: EntityId) -> Option<&Word> {
        self.place(id.0 / 64).map(|at| &self.words[at])
    }

    /// The place of word `number`.
    #[inline]
    fn place(&self, number: u64) -> Option<usize> {
        let near = number.wrapping_sub(self.base);
        if near < self.near as u64 {
            return Some(near as usize);
        }
        let spans = self.spans.partition_point(|span| span.base <= number);
        let span = self.spans[spans.checked_sub(1)?];
        let at = number - span.base;
        (at < span.len as u64).then(|| span.from + at as usize)
    }

    /// `id`, after every other, is row `row`.
    #[inline(always)]
    pub(crate) fn push(&mut self, id: EntityId, row: usize) {
        let (number, bit) = (id.0 / 64, 1 << (id.0 % 64));
        match self.words.last_mut() {
            Some(word) if number == self.last => word.held |= bit,
            _ => self.hold(number, bit, row),
        }
    }

    /// `id`, the last, is no more.
    pub(crate) fn pop(&mut self, id: EntityId) {
        if let Some(at) = self.place(id.0 / 64) {
            self.words[at].held &= !(1 << (id.0 % 64));
        }
        self.trim();
    }

    /// A word after the last: `number`, which holds `held` and has `before` rows before it. The words between the last
    /// and it are kept, holding nothing, while there are few for the rows there are; else it begins a span.
    #[inline(never)]
    fn hold(&mut self, number: u64, held: u64, before: usize) {
        let first = self.spans.len() == 1;
        self.last = number;
        if let Some(span) = self.spans.last_mut() {
            let len = number - span.base + 1;
            if len == span.len as u64 + 1 || len <= (2 * before + 8).saturating_sub(span.from) as u64 {
                self.words.resize(span.from + len as usize - 1, Word { held: 0, before: before as u64 });
                self.words.push(Word { held, before: before as u64 });
                span.len = len as usize;
                if first {
                    self.near = span.len;
                }
                return;
            }
        } else {
            self.base = number;
            self.near = 1;
        }
        self.spans.push(Span { base: number, from: self.words.len(), len: 1 });
        self.words.push(Word { held, before: before as u64 });
    }

    /// Drop the last words while they hold nothing.
    fn trim(&mut self) {
        while self.words.last().is_some_and(|word| word.held == 0) {
            self.words.pop();
            let last = self.spans.len() - 1;
            self.spans[last].len -= 1;
            if last == 0 {
                self.near -= 1;
            }
            if self.spans[last].len == 0 {
                self.spans.pop();
            }
            self.last = self.spans.last().map_or(NO_WORD, |span| span.base + span.len as u64 - 1);
        }
    }

    /// The rows marked in `gone` (a bit each) are no more; `ids` are those of the rows as they still are, `left` how
    /// many stay. Whether every word is still worth having: else [`Ranks::rank`] is due.
    pub(crate) fn drop_gone(&mut self, ids: &[EntityId], gone: &[u64], left: usize) -> bool {
        // The word of the first row gone: none before it changes.
        let mut first = None;
        for row in rows_marked(gone) {
            let id = ids[row].0;
            if let Some(at) = self.place(id / 64) {
                self.words[at].held &= !(1 << (id % 64));
                first.get_or_insert(at);
            }
        }
        if let Some(first) = first {
            count(&mut self.words[first..]);
        }
        self.trim();
        // Words left empty between the others are worth a pass over the rows once they are most: of what there are for
        // so few rows, or of those that came since the last pass, as where the first of a column go while others come.
        self.words.len() <= 3 * left + 16 && self.words.len() <= 2 * self.ranked + 64
    }

    /// `ids` (in order) are rows as well now. False if one of them has no word: [`Ranks::rank`] is due.
    pub(crate) fn adopt(&mut self, ids: &[EntityId]) -> bool {
        let Some(first) = ids.first() else { return true };
        let Some(first) = self.place(first.0 / 64) else { return false };
        for id in ids {
            let Some(at) = self.place(id.0 / 64) else { return false };
            self.words[at].held |= 1 << (id.0 % 64);
        }
        count(&mut self.words[first..]);
        true
    }

    /// Every word both hold ids of, in order.
    pub(crate) fn both(&self, other: &Ranks, mut visit: impl FnMut(Word, Word)) {
        let (mut i, mut j) = (0, 0);
        while i < self.spans.len() && j < other.spans.len() {
            let (a, b) = (self.spans[i], other.spans[j]);
            let (a_end, b_end) = (a.base + a.len as u64, b.base + b.len as u64);
            let (lo, hi) = (a.base.max(b.base), a_end.min(b_end));
            if lo < hi {
                let (from_a, from_b) = (a.from + (lo - a.base) as usize, b.from + (lo - b.base) as usize);
                let n = (hi - lo) as usize;
                for (&x, &y) in self.words[from_a..from_a + n].iter().zip(&other.words[from_b..from_b + n]) {
                    if x.held & y.held != 0 {
                        visit(x, y);
                    }
                }
            }
            if a_end <= b_end {
                i += 1;
            }
            if b_end <= a_end {
                j += 1;
            }
        }
    }
}

/// Have `words`, one after another, say how many rows are before each, as the first does.
pub(crate) fn count(words: &mut [Word]) {
    let mut before = words.first().map_or(0, |word| word.before);
    for word in words {
        word.before = before;
        before += u64::from(word.held.count_ones());
    }
}

/// The rows marked in `marks` (a bit each), in order.
pub(crate) fn rows_marked(marks: &[u64]) -> impl Iterator<Item = usize> + '_ {
    marks.iter().enumerate().flat_map(|(at, &word)| {
        std::iter::successors(Some(word), |bits| Some(bits & bits.wrapping_sub(1)))
            .take_while(|&bits| bits != 0)
            .map(move |bits| at * 64 + bits.trailing_zeros() as usize)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Everything asked of `ranks` is what a set of the same ids answers.
    fn check(ranks: &Ranks, ids: &[EntityId], what: &str) {
        for (row, &id) in ids.iter().enumerate() {
            assert_eq!(ranks.row(id), Some(row), "{what}: {id:?}");
        }
        let near = ids.iter().flat_map(|id| [id.0.wrapping_sub(1), id.0 + 1, id.0 ^ 64, id.0 + 640, id.0 / 2]);
        for id in near.chain([0, 1, 63, 64, u64::MAX]).map(EntityId) {
            let at = ids.binary_search(&id);
            assert_eq!(ranks.row(id), at.ok(), "{what}: {id:?}");
            assert_eq!(ranks.before(id), at.unwrap_or_else(|at| at), "{what}: before {id:?}");
        }
        assert!(ranks.words.len() <= 3 * ids.len() + 16, "{what}: {} words of {} ids", ranks.words.len(), ids.len());
        assert_eq!(ranks.spans.iter().map(|s| s.len).sum::<usize>(), ranks.words.len(), "{what}");
        assert_eq!(ranks.near, ranks.spans.first().map_or(0, |s| s.len), "{what}");
        assert_eq!(ranks.last, ranks.spans.last().map_or(NO_WORD, |s| s.base + s.len as u64 - 1), "{what}");
    }

    #[test]
    fn ranks_answer_as_a_sorted_list_does() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        for round in 0..200 {
            // Runs of ids near each other, with now and then a leap to another partition's.
            let (stride, leap) = (1 + next(90), 1 + next(40));
            let mut ids: Vec<EntityId> = Vec::new();
            let mut ranks = Ranks::default();
            let mut at = next(300);
            for step in 0..300 {
                match next(10) {
                    0..6 => {
                        at += 1 + next(stride) + if next(leap) == 0 { next(1 << 40) } else { 0 };
                        ranks.push(EntityId(at), ids.len());
                        ids.push(EntityId(at));
                    }
                    6 => {
                        if let Some(id) = ids.pop() {
                            ranks.pop(id);
                        }
                    }
                    8 if !ids.is_empty() => {
                        // Late ones, among those there are.
                        let mut late: Vec<EntityId> = (0..1 + next(4))
                            .map(|_| EntityId(ids[next(ids.len() as u64) as usize].0.saturating_sub(next(70))))
                            .filter(|id| ids.binary_search(id).is_err())
                            .collect();
                        late.sort_unstable();
                        late.dedup();
                        ids.extend(&late);
                        ids.sort_unstable();
                        if !ranks.adopt(&late) {
                            ranks.rank(&ids);
                        }
                    }
                    7 if step % 7 == 0 => {
                        let share = 1 + next(6);
                        let mut gone = vec![0_u64; ids.len().div_ceil(64)];
                        let kept: Vec<EntityId> = (0..ids.len())
                            .filter(|&row| {
                                let goes = next(6) < share;
                                gone[row / 64] |= u64::from(goes) << (row % 64);
                                !goes
                            })
                            .map(|row| ids[row])
                            .collect();
                        assert_eq!(rows_marked(&gone).count(), ids.len() - kept.len());
                        if !ranks.drop_gone(&ids, &gone, kept.len()) {
                            ranks.rank(&kept);
                        }
                        ids = kept;
                    }
                    _ => {}
                }
                if step % 23 == 0 {
                    check(&ranks, &ids, &format!("round {round}, step {step}"));
                }
            }
            check(&ranks, &ids, &format!("round {round}"));
            let mut anew = Ranks::default();
            anew.rank(&ids);
            check(&anew, &ids, &format!("round {round}, ranked anew"));

            // What both hold is the intersection of the two sets.
            let mut others = BTreeSet::new();
            for id in &ids {
                if next(3) == 0 {
                    others.insert(*id);
                }
                if next(5) == 0 {
                    others.insert(EntityId(id.0 + 1 + next(100)));
                }
            }
            let others: Vec<EntityId> = others.into_iter().collect();
            let mut theirs = Ranks::default();
            theirs.rank(&others);
            let mut both = Vec::new();
            ranks.both(&theirs, |a, b| {
                let mut bits = a.held & b.held;
                while bits != 0 {
                    let bit = bits & bits.wrapping_neg();
                    both.push((a.row(bit), b.row(bit)));
                    bits ^= bit;
                }
            });
            let expected: Vec<(usize, usize)> = (0..ids.len())
                .filter_map(|row| others.binary_search(&ids[row]).ok().map(|other| (row, other)))
                .collect();
            assert_eq!(both, expected, "round {round}");
        }
    }
}
