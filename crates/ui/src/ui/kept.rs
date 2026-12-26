//! What a frame need not paint again: a document in pieces, each standing as it was painted while
//! nothing it shows changes ([`Kept`]), and the rows of quads and reports a frame leaves in place
//! where they did ([`Quads`], [`Reports`]).
//!
//! What a node is painted from is what it binds, where it is laid out, what it is painted within
//! ([`Above`]), its animation state and the pictures in the atlas. A piece is painted again when
//! one of those moved, and until it comes to rest: a frame that would step nothing in it on and
//! draw it the same is what it stands for.

use std::ops::Range;

use crate::doc::{Document, Reads};
use crate::value::Lookup;
use crate::{NodeReport, Quad, Value};
use super::layout::Laid;
use super::paint::Above;

/// How many nodes a piece has at most: few enough that painting one again is cheap, and enough that
/// looking at each costs less than they do.
const PIECE: usize = 24;

/// A document's nodes as they are painted: a few on the way down, painted every frame, and under
/// them the pieces.
pub(super) struct Kept {
    /// The root first.
    pub spines: Vec<Spine>,
    pub pieces: Vec<Piece>,
    /// Each node's piece, none for a node of the spines.
    piece_of: Vec<Option<u32>>,
    /// What the document bound last frame, by slot.
    last: Vec<Option<Value>>,
    /// What decides a node's place in the layout changed.
    pub restyle: bool,
    /// What restyling, placing labels and painting the spines warned of.
    pub restyled: Vec<String>,
    pub labelled: Vec<String>,
    pub spined: Vec<String>,
    /// The warnings of some part are not what they were.
    pub told: bool,
    /// Quads in the making.
    pub fresh: Vec<Quad>,
}

/// A node with too much under it for one piece, or one with a node in it that takes the moment
/// ([`attends`](crate::doc::Node::attends)): where the foe stands moves every frame, and what such a
/// node does about it is all that the pieces under it are to know of it ([`Above`]).
pub(super) struct Spine {
    pub node: usize,
    pub parts: Vec<Part>,
    /// The last frame it was painted, and its own quads and report in it.
    pub shown: u64,
    pub quads: Range<usize>,
    pub report: usize,
}

/// What is under a spine, in the order it is painted.
#[derive(Clone, Copy)]
pub(super) enum Part {
    Spine(usize),
    Piece(usize),
}

/// Nodes painted together or not at all: the trees of a few siblings.
#[derive(Default)]
pub(super) struct Piece {
    pub nodes: Range<usize>,
    /// A node in it animates with another of its key: whatever it reads, it may be moved.
    pub shared: bool,
    /// Something it is painted from changed since it was.
    pub stale: bool,
    /// The last frame would paint it again as it is.
    pub rests: bool,
    pub above: Above,
    /// Which pictures its quads show ([`Ui::pictured`](super::Ui)).
    pub pictured: u64,
    /// The last frame it was painted, and the last that showed it (painted, or as it was).
    pub painted: u64,
    pub shown: u64,
    /// Its quads and reports among that frame's.
    pub quads: Range<usize>,
    pub reports: Range<usize>,
    /// The shelves of the atlas its quads read from, by their first row.
    pub shelves: Vec<u32>,
    pub warnings: Vec<String>,
    /// Its warnings were among the last frame's.
    said: bool,
}

impl Kept {
    pub fn new(doc: &Document) -> Kept {
        let mut kept = Kept {
            spines: Vec::new(),
            pieces: Vec::new(),
            piece_of: vec![None; doc.nodes.len()],
            last: vec![None; doc.bindings.len()],
            restyle: true,
            restyled: Vec::new(),
            labelled: Vec::new(),
            spined: Vec::new(),
            told: true,
            fresh: Vec::new(),
        };
        let mut keyed = vec![0u32; doc.states];
        doc.nodes.iter().for_each(|node| keyed[node.state] += 1);
        kept.plan(doc, 0, &keyed);
        kept
    }

    /// Make node `at` a spine, and pieces of what is under it. Returns its place.
    fn plan(&mut self, doc: &Document, at: usize, keyed: &[u32]) -> usize {
        let spine = self.spines.len();
        self.spines.push(Spine { node: at, parts: Vec::new(), shown: 0, quads: 0..0, report: 0 });
        let mut parts = Vec::new();
        let end = if doc.nodes[at].text.is_some() { at + 1 } else { doc.nodes[at].end };
        let mut child = at + 1;
        while child < end {
            let apart = |at: usize| doc.nodes[at].end - at > PIECE || doc.nodes[at].attends;
            if apart(child) {
                parts.push(Part::Spine(self.plan(doc, child, keyed)));
                child = doc.nodes[child].end;
                continue;
            }
            let from = child;
            while child < end && !apart(child) && doc.nodes[child].end - from <= PIECE {
                child = doc.nodes[child].end;
            }
            parts.push(Part::Piece(self.pieces.len()));
            self.piece_of[from..child].fill(Some(self.pieces.len() as u32));
            let shared = doc.nodes[from..child].iter().any(|node| keyed[node.state] > 1);
            self.pieces.push(Piece { nodes: from..child, shared, ..Piece::default() });
        }
        self.spines[spine].parts = parts;
        spine
    }

    /// Something node `at` is painted from changed.
    pub fn stale(&mut self, at: usize) {
        if let Some(piece) = self.piece_of[at] {
            self.pieces[piece as usize].stale = true;
        }
    }

    /// Everything is laid out anew, its texts filled again and what is wrong with them with it.
    pub fn forget(&mut self) {
        (self.restyle, self.told) = (true, true);
        self.pieces.iter_mut().for_each(|piece| piece.stale = true);
    }

    /// Nothing is kept: every piece is painted next frame, and what is wrong told again.
    #[cfg(test)]
    pub fn forget_pieces(&mut self) {
        self.told = true;
        self.pieces.iter_mut().for_each(|piece| piece.stale = true);
    }

    /// Note which of what the document binds changed since the last frame, and what reads it.
    pub fn compare(&mut self, doc: &Document, values: Lookup<'_>, layout: &mut Laid) {
        for (slot, readers) in doc.readers.iter().enumerate() {
            let now = values.at(slot);
            if same(self.last[slot].as_ref(), now) {
                continue;
            }
            match (&mut self.last[slot], now) {
                (Some(Value::Text(last)), Some(Value::Text(now))) => last.clone_from(now),
                (last, now) => *last = now.cloned(),
            }
            for reader in readers {
                match reader.reads {
                    Reads::Layout => self.restyle = true,
                    Reads::Text => layout.refill(doc.nodes[reader.node].text_ordinal),
                    Reads::Paint => {}
                }
                self.stale(reader.node);
            }
        }
    }

    /// Bring `warnings` up to date with what every part shown in `frame` warns of: each once, in
    /// order.
    pub fn tell(&mut self, frame: u64, layout: &Laid, warnings: &mut Vec<String>) {
        for piece in &mut self.pieces {
            let says = piece.shown == frame && !piece.warnings.is_empty();
            self.told |= says != piece.said;
            piece.said = says;
        }
        if !std::mem::take(&mut self.told) {
            return;
        }
        let pieces = self.pieces.iter().filter(|piece| piece.said).flat_map(|piece| &piece.warnings);
        let mut all: Vec<&String> = layout
            .warnings()
            .chain([&self.restyled, &self.labelled, &self.spined].into_iter().flatten())
            .chain(pieces)
            .collect();
        all.sort_unstable();
        all.dedup();
        *warnings = all.into_iter().cloned().collect();
    }
}

/// Whether a value reads as it did: to the bit, as text writes a number's sign and a NaN is itself.
fn same(last: Option<&Value>, now: Option<&Value>) -> bool {
    match (last, now) {
        (Some(Value::Number(last)), Some(Value::Number(now))) => last.to_bits() == now.to_bits(),
        (last, now) => last == now,
    }
}

/// A frame's quads, written over the last one's: what stands where it was is not touched. From the
/// first place something comes or goes, what is left of the last frame's is put aside and copied from.
#[derive(Default)]
pub(super) struct Quads {
    row: Vec<Quad>,
    /// How many are this frame's.
    len: usize,
    aside: Option<Aside<Quad>>,
    /// Room for what is put aside.
    room: Vec<Quad>,
}

/// What a row held from `from` on.
struct Aside<T> {
    from: usize,
    rest: Vec<T>,
}

impl Quads {
    pub fn begin(&mut self) {
        self.len = 0;
        if let Some(aside) = self.aside.take() {
            self.room = aside.rest;
        }
    }

    /// This frame's so far (all, once it is finished).
    pub fn all(&self) -> &[Quad] {
        &self.row[..self.len]
    }

    pub fn all_mut(&mut self) -> &mut [Quad] {
        &mut self.row[..self.len]
    }

    /// Next come those at `last` among the last frame's, as they were: where they are now.
    pub fn keep(&mut self, last: Range<usize>) -> Range<usize> {
        if last.is_empty() {
            return self.len..self.len;
        }
        if self.aside.is_none() && last.start == self.len {
            self.len = last.end;
            return last;
        }
        self.set_aside();
        let aside = self.aside.as_ref().expect("set aside");
        self.row.extend_from_slice(&aside.rest[last.start - aside.from..last.end - aside.from]);
        self.added()
    }

    /// Next come `quads`, in place of those at `last` among the last frame's.
    pub fn put(&mut self, last: Range<usize>, quads: &[Quad]) -> Range<usize> {
        if quads.is_empty() {
            return self.len..self.len;
        }
        if self.aside.is_none() && last.start == self.len && last.len() == quads.len() {
            self.row[last.clone()].copy_from_slice(quads);
            self.len = last.end;
            return last;
        }
        self.set_aside();
        self.row.extend_from_slice(quads);
        self.added()
    }

    fn set_aside(&mut self) {
        if self.aside.is_none() {
            let mut rest = std::mem::take(&mut self.room);
            rest.clear();
            rest.extend_from_slice(&self.row[self.len..]);
            self.row.truncate(self.len);
            self.aside = Some(Aside { from: self.len, rest });
        }
    }

    fn added(&mut self) -> Range<usize> {
        let from = std::mem::replace(&mut self.len, self.row.len());
        from..self.len
    }

    pub fn finish(&mut self) {
        self.row.truncate(self.len);
    }
}

/// A frame's node reports, written over the last one's as [`Quads`] are: a report in its place keeps
/// its name, which is not made again.
#[derive(Default)]
pub(super) struct Reports {
    row: Vec<NodeReport>,
    len: usize,
    aside: Option<Aside<NodeReport>>,
    /// Where the next one was among the last frame's, if it was there.
    was: usize,
}

impl Reports {
    /// A frame starts after the one that made `last`.
    pub fn begin(&mut self, last: Vec<NodeReport>) {
        (self.row, self.len, self.aside) = (last, 0, None);
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// What is reported from now on was at `was` among the last frame's, if anywhere.
    pub fn from(&mut self, was: usize) {
        self.was = was;
    }

    /// Next come those at `last` among the last frame's, as they were: where they are now.
    pub fn keep(&mut self, last: Range<usize>) -> Range<usize> {
        if last.is_empty() {
            return self.len..self.len;
        }
        if self.aside.is_none() && last.start == self.len {
            self.len = last.end;
            return last;
        }
        // Taken, not copied: a name is reported once by what is kept.
        let aside = self.set_aside();
        let kept: Vec<NodeReport> = aside.rest[last.start - aside.from..last.end - aside.from]
            .iter_mut()
            .map(|last| NodeReport { id: std::mem::take(&mut last.id), ..*last })
            .collect();
        self.row.extend(kept);
        let from = std::mem::replace(&mut self.len, self.row.len());
        from..self.len
    }

    pub fn report(&mut self, name: &str, rect: [f32; 4], opacity: f32) {
        let was = self.was;
        self.was += 1;
        if self.aside.is_none()
            && let Some(report) = self.row.get_mut(self.len)
            && report.id == name
        {
            (report.rect, report.opacity) = (rect, opacity);
            self.len += 1;
            return;
        }
        let aside = self.set_aside();
        let last = was.checked_sub(aside.from).and_then(|at| aside.rest.get_mut(at)).filter(|last| last.id == name);
        let id = last.map_or_else(|| name.to_owned(), |last| std::mem::take(&mut last.id));
        self.row.push(NodeReport { id, rect, opacity });
        self.len = self.row.len();
    }

    /// What is left of the last frame's, put aside.
    fn set_aside(&mut self) -> &mut Aside<NodeReport> {
        let (row, len) = (&mut self.row, self.len);
        self.aside.get_or_insert_with(|| Aside { from: len, rest: row.split_off(len) })
    }

    pub fn finish(&mut self) -> Vec<NodeReport> {
        self.row.truncate(self.len);
        self.aside = None;
        std::mem::take(&mut self.row)
    }
}
