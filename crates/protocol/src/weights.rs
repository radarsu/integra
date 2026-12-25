//! Where a state's bytes went ([`Weights`]).
use std::collections::BTreeMap;

use crate::cut::{Column, Cut, span};

/// Where a state's bytes went, by what holds them ([`crate::StateEncoder::encode_cut`]):
/// each column of the snapshot (a component type) with its bytes in the snapshot and the bytes
/// the payload carries for it (what changed since the baseline, to a fraction of a byte; all of it
/// in a whole state, before compression), and, if asked, those of each entity's rows.
#[derive(Debug, Default, Clone)]
pub struct Weights {
    /// Count bytes by entity too ([`Weights::entities`]).
    pub by_entity: bool,
    /// Whether the state went whole (no baseline).
    pub full: bool,
    /// The snapshot's bytes, the payload's (a whole state's before compression) and the encoded
    /// message's.
    pub snapshot: usize,
    pub payload: usize,
    pub wire: usize,
    /// Every column of the snapshot, in its order: numbers only, each state's written over the
    /// last's. [`Cut::column_names`] names them, for whoever shows them.
    pub columns: Vec<ColumnWeight>,
    /// The payload's bytes of the header, the list of entities and which columns changed.
    pub other: f64,
    /// The snapshot's bytes that were not read: of the sections their marks told unchanged.
    pub unread: usize,
    /// The payload's bytes of each entity's rows, by entity id, when [`Weights::by_entity`].
    pub entities: BTreeMap<u64, f64>,
}

/// One column's part of a state ([`Weights`]).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct ColumnWeight {
    /// Its bytes in the snapshot (name, ids and values).
    pub snapshot: usize,
    /// The payload's bytes that carry it.
    pub payload: f64,
}

impl Weights {
    /// Start weighing `cut`: its columns sized, nothing carried yet.
    pub(crate) fn start(&mut self, cut: &Cut) {
        self.other = 0.0;
        self.unread = 0;
        self.entities.clear();
        self.snapshot = cut.snapshot.len();
        self.columns.clear();
        if let Some(marks) = &cut.marks {
            let sized = |column| ColumnWeight { snapshot: span(marks, column).len(), payload: 0.0 };
            self.columns.extend((0..marks.len() - 1).map(sized));
        }
    }

    /// The payload carries the whole of `cut`.
    pub(crate) fn whole(&mut self, cut: &Cut) {
        self.start(cut);
        let Some(marks) = &cut.marks else {
            self.other = cut.snapshot.len() as f64;
            return;
        };
        self.other = (marks[0].end + 4) as f64;
        for (column, weight) in self.columns.iter_mut().enumerate() {
            weight.payload = weight.snapshot as f64;
            if self.by_entity
                && let Some(read) = Column::at(&cut.snapshot, span(marks, column).start)
            {
                for row in 0..read.count() {
                    *self.entities.entry(read.id(row)).or_default() += read.size as f64;
                }
            }
        }
    }
}
