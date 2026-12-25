//! Cutting what a viewer is sent from a world, at the cost of what changed.
//!
//! A server cuts a view for every client every state, so what one costs must follow what changed since the last, not
//! what there is. A [`ViewCache`] keeps each column as one viewer was last shown it, and writes it again only when its
//! contents are others (its stamp), when the view treats its rows otherwise, or when an entity in it went into hiding or
//! came out. A cache can also be kept for several viewers at once ([`World::view_sections`]): what they are shown alike,
//! cut once and lent to each ([`World::shared_snapshot`]), who cuts only the columns that are its own.
//!
//! A view is data ([`Shown`]), not a question asked of every row: a column is cut by finding which of its rows go
//! (an `and` of its ids' words with those of whoever is hidden: `crate::ranks`) and copying the runs between them.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::ComponentInfo;
use crate::column::{AnyColumn, Rows};
use crate::id::EntityId;
use crate::ranks::Ranks;
use crate::snapshot::{HEADER, Snapshot, header, put_column_name, put_in_one};
use crate::view::{Said, Shown, View};
use crate::world::World;

/// What was kept of the last snapshot one viewer was sent, or of what several are shown alike: whom it left out, and
/// each column's bytes with the column's stamp. Not state, and nothing in it ever reaches the bytes but what a fresh
/// [`World::filtered_snapshot`] of the same view would write.
#[derive(Default)]
pub struct ViewCache {
    fingerprint: u64,
    out: Out,
    entities: Kept,
    columns: Vec<Kept>,
    /// The sections of the last snapshot made ([`ViewCache::take_marks`]), and its header (`None`: the cache was last
    /// brought up without making one, or they were given).
    marks: Vec<SectionMark>,
    marked: Option<[u8; HEADER]>,
    /// How many columns the last view took from what was kept, and how many it cut.
    reused: usize,
    cut: usize,
    /// Scratch: the key for the column at hand, and who is out for this view and not for another.
    key: Vec<u8>,
    turned: Turned,
    apart: Turned,
}

/// A section as a view shows it.
#[derive(Default)]
struct Kept {
    /// The stamp of what it was cut from (0: nothing kept).
    stamp: u64,
    /// Which bytes `section` holds ([`SectionMark::token`]): a new one each time it is written (0: nothing kept).
    token: u64,
    /// Whether the last view took this section from a shared cache instead (and so kept none of it here).
    lent: bool,
    /// What the view does with the column besides leaving rows out ([`Cutter::key`]).
    key: Vec<u8>,
    section: Vec<u8>,
}

impl Kept {
    /// What is kept holds for whom the cache last left out, so a section taken from a shared cache is dropped here: left
    /// kept, it would miss whoever came into or went out of sight while it was not looked at.
    fn lend(&mut self) {
        self.lent = true;
        if self.stamp != 0 {
            (self.stamp, self.token, self.section) = (0, 0, Vec::new());
        }
    }

    /// The section is written anew, from what has `stamp`.
    fn anew(&mut self, stamp: u64) -> &mut Vec<u8> {
        self.stamp = stamp;
        self.token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        self.section.clear();
        &mut self.section
    }
}

/// One section of a snapshot a [`ViewCache`] made ([`ViewCache::take_marks`]): where it ends in the
/// snapshot's bytes (it starts where the one before ends: the list of entities after the header,
/// the first column four bytes after that list, each other column after the one before), and which
/// bytes it holds, as a number: two sections with the same token hold the same bytes, whichever
/// snapshots of this process they are in and whichever caches made them. Every token comes from
/// one process-wide counter, taken when a cache writes a section and never handed out again, and
/// a section a snapshot takes from a shared cache ([`World::shared_snapshot`]) has the token that
/// cache wrote it under. The converse does not hold (a section cut anew takes a new token,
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

impl ViewCache {
    /// The sections of `snapshot` if it is the last snapshot [`World::cached_snapshot`] or
    /// [`World::shared_snapshot`] made through this cache, as it returned it: its list of
    /// entities, then each of its columns, in their order. A section the snapshot took from a
    /// shared cache has the token that cache has for it: the same in every view cut through it,
    /// and from one of a client's snapshots to the next for as long as the shared cache does not
    /// write that section again. They are given once: `None` the next time, for any other bytes,
    /// and after a use that made none ([`World::view_sections`]), so marks never outlive the
    /// snapshot they are of (a view that makes its next snapshot some other way has none). What a
    /// state encoder goes by to tell which sections of two of a client's snapshots are the same
    /// without reading them, so whoever changes a snapshot's bytes after it was made must not ask
    /// for its marks.
    pub fn take_marks(&mut self, snapshot: &[u8]) -> Option<Vec<SectionMark>> {
        let header = self.marked.take()?;
        let made = self.marks.last().is_some_and(|last| last.end == snapshot.len())
            && snapshot.get(..HEADER) == Some(&header[..]);
        made.then(|| std::mem::take(&mut self.marks))
    }

    /// How many columns the last [`World::cached_snapshot`] copied from a cache (this one or a
    /// shared one), and how many it cut anew.
    pub fn last(&self) -> (usize, usize) {
        (self.reused, self.cut)
    }
}

/// Whom a view leaves out, ascending, and where each is among them.
#[derive(Default)]
struct Out {
    hidden: Vec<EntityId>,
    redacted: Vec<EntityId>,
    hidden_ranks: Ranks,
    /// Both: whose rows a column seen only in full view leaves out.
    unseen: Vec<EntityId>,
    unseen_ranks: Ranks,
}

impl Out {
    fn of(shown: &Shown<'_>) -> Out {
        let mut out = Out::default();
        out.follow(shown);
        out
    }

    /// Leave out whom `shown` does.
    fn follow(&mut self, shown: &Shown<'_>) {
        let (hides, redacts) = (self.hidden != shown.hidden, self.redacted != shown.redaction.ids());
        if hides {
            self.hidden.clear();
            self.hidden.extend_from_slice(shown.hidden);
            self.hidden_ranks.rank(&self.hidden);
        }
        if redacts {
            self.redacted.clear();
            self.redacted.extend_from_slice(shown.redaction.ids());
        }
        if hides || redacts {
            self.unseen.clear();
            put_either(&self.hidden, &self.redacted, &mut self.unseen);
            self.unseen_ranks.rank(&self.unseen);
        }
    }

    /// Those whose rows a view leaves out of `info`'s column.
    fn of_column(&self, info: &ComponentInfo) -> &Ranks {
        if info.view == View::Always { &self.hidden_ranks } else { &self.unseen_ranks }
    }
}

/// Who is hidden, and who redacted, by one of two views and not the other.
#[derive(Default)]
struct Turned {
    hidden: Vec<EntityId>,
    redacted: Vec<EntityId>,
}

impl Turned {
    fn between(&mut self, was: &Out, shown: &Shown<'_>) {
        self.hidden.clear();
        put_in_one(&was.hidden, shown.hidden, &mut self.hidden);
        self.redacted.clear();
        if !crate::fault!("kernel.redaction_key_omits_ids") {
            put_in_one(&was.redacted, shown.redaction.ids(), &mut self.redacted);
        }
    }

    /// Whether any of them has a row of `info`'s column that one view shows and the other does not.
    fn in_column(&self, info: &ComponentInfo, rows: &Rows) -> bool {
        holds_any(rows, &self.hidden) || (info.view != View::Always && holds_any(rows, &self.redacted))
    }
}

/// Whether `rows` hold any of `ids` (ascending).
fn holds_any(rows: &Rows, ids: &[EntityId]) -> bool {
    if rows.len() < ids.len() {
        return rows.alive().any(|id| ids.binary_search(&id).is_ok());
    }
    ids.iter().any(|&id| rows.position(id).is_some())
}

/// The ids in either of two ascending lists, ascending.
fn put_either(a: &[EntityId], b: &[EntityId], out: &mut Vec<EntityId>) {
    let mut b = b.iter().copied().peekable();
    for &id in a {
        while let Some(before) = b.next_if(|&other| other < id) {
            out.push(before);
        }
        b.next_if_eq(&id);
        out.push(id);
    }
    out.extend(b);
}

/// The runs of `rows` that are neither gone nor among `out`.
fn kept_rows(rows: &Rows, out: &Ranks, runs: &mut Vec<Range<usize>>) {
    runs.clear();
    let mut from = 0;
    let mut leave = |row: usize| {
        if row > from {
            runs.push(from..row);
        }
        from = row + 1;
    };
    if rows.dirty() {
        for (row, &id) in rows.ids.iter().enumerate() {
            if rows.is_gone(row) || out.row(id).is_some() {
                leave(row);
            }
        }
    } else {
        rows.ranks().both(out, |held, gone| {
            let mut bits = held.held & gone.held;
            while bits != 0 {
                leave(held.row(bits & bits.wrapping_neg()));
                bits &= bits - 1;
            }
        });
    }
    if from < rows.ids.len() {
        runs.push(from..rows.ids.len());
    }
}

/// Append these rows' ids as a snapshot holds them: their count, then each.
fn put_id_runs(rows: &Rows, runs: &[Range<usize>], out: &mut Vec<u8>) {
    out.extend_from_slice(&(runs.iter().map(Range::len).sum::<usize>() as u32).to_le_bytes());
    put_rows(bytemuck::cast_slice(&rows.ids), 8, runs, out);
}

/// How much a short run is copied by at a time.
const PIECE: usize = 32;

/// Append these rows of a list of `size` bytes each. Where a few of many are left out most runs are short, and
/// copying one by whole pieces, past its end where there is room (the next run writes over that), costs less than a
/// call that copies any length (as LZ4 decoders copy).
fn put_rows(rows: &[u8], size: usize, runs: &[Range<usize>], out: &mut Vec<u8>) {
    if let [run] = runs {
        out.extend_from_slice(&rows[run.start * size..run.end * size]);
        return;
    }
    let mut at = out.len();
    let end = at + runs.iter().map(Range::len).sum::<usize>() * size;
    out.resize(end + PIECE, 0);
    for run in runs {
        let (from, len) = (run.start * size, run.len() * size);
        if len <= 4 * PIECE && from + len + PIECE <= rows.len() {
            for k in (0..len).step_by(PIECE) {
                out[at + k..at + k + PIECE].copy_from_slice(&rows[from + k..from + k + PIECE]);
            }
        } else {
            out[at..at + len].copy_from_slice(&rows[from..from + len]);
        }
        at += len;
    }
    out.truncate(end);
}

/// Append these rows of a column as a snapshot holds them.
fn put_runs(info: &ComponentInfo, column: &dyn AnyColumn, runs: &[Range<usize>], out: &mut Vec<u8>) {
    let kept: usize = runs.iter().map(Range::len).sum();
    out.reserve(2 + info.name.len() + 12 + kept * (8 + info.size) + PIECE);
    put_column_name(info, out);
    put_id_runs(column.rows(), runs, out);
    put_rows(column.bytes(), info.size, runs, out);
}

/// Cuts columns as one view shows them.
struct Cutter<'a> {
    shown: Shown<'a>,
    /// Of each column, whether the view's rewrites say anything of it.
    rewritten: Vec<bool>,
    /// The rows a column keeps.
    runs: Vec<Range<usize>>,
    /// Scratch.
    other_runs: Vec<Range<usize>>,
    said: Vec<(EntityId, Said<'a>)>,
    /// What is said of rows the column has, by row.
    spoken: Vec<(usize, Said<'a>)>,
}

impl<'a> Cutter<'a> {
    fn new(world: &World, shown: &Shown<'a>) -> Self {
        let mut rewritten = vec![false; world.columns.len()];
        for at in shown.rewrites.components().filter_map(|type_id| world.schema.place_of(type_id)) {
            rewritten[at] = true;
        }
        Cutter {
            shown: *shown,
            rewritten,
            runs: Vec::new(),
            other_runs: Vec::new(),
            said: Vec::new(),
            spoken: Vec::new(),
        }
    }

    /// Everything the view does with column `at` besides leaving out the rows of whoever is `out`, written to `key`:
    /// two views that write the same and leave out the same rows show the column the same. Of an owner-only one, it is
    /// whose row alone is shown (nobody's while that entity is out), whoever else is out, or that everyone's are.
    fn key(&self, at: usize, info: &ComponentInfo, out: &Out, key: &mut Vec<u8>) {
        key.clear();
        if info.view.ownership().is_some() {
            let owner = self.owner(info, out);
            key.push(owner.is_some() as u8);
            key.extend_from_slice(&owner.map_or(0, |owner| owner.0).to_le_bytes());
        }
        if self.rewritten[at] {
            self.shown.rewrites.component_key(info, key);
        }
    }

    /// Whose row alone of an owner-only column is shown ([`EntityId::NONE`]: nobody's); `None` if rows are not shown by
    /// whose they are.
    fn owner(&self, info: &ComponentInfo, out: &Out) -> Option<EntityId> {
        let (relation, owners) = info.view.ownership().zip(self.shown.owners)?;
        let owner = owners.of(relation).filter(|&id| out.unseen_ranks.row(id).is_none());
        Some(owner.unwrap_or(EntityId::NONE))
    }

    /// Append column `at` as the view shows it.
    fn column(&mut self, at: usize, info: &ComponentInfo, column: &dyn AnyColumn, out: &Out, section: &mut Vec<u8>) {
        let rows = column.rows();
        match self.owner(info, out) {
            _ if info.view == View::Never => self.runs.clear(),
            Some(owner) => {
                self.runs.clear();
                self.runs.extend(rows.position(owner).map(|row| row..row + 1));
            }
            None => kept_rows(rows, out.of_column(info), &mut self.runs),
        }
        self.spoken.clear();
        if self.rewritten[at] {
            self.rewrite(info, rows);
        }
        put_runs(info, column, &self.runs, section);
        // What is shown otherwise lies over what it is.
        let kept: usize = self.runs.iter().map(Range::len).sum();
        let values = section.len() - kept * info.size;
        let (mut runs, mut before) = (self.runs.iter().peekable(), 0);
        for (row, said) in &self.spoken {
            let Said::Shown(value) = said else { continue };
            while let Some(run) = runs.next_if(|run| run.end <= *row) {
                before += run.len();
            }
            if let Some(run) = runs.peek().filter(|run| run.start <= *row) {
                let at = values + (before + row - run.start) * info.size;
                section[at..at + info.size].copy_from_slice(value);
            }
        }
    }

    /// Leave out of the runs the rows the view withholds, and find what it says of the others.
    fn rewrite(&mut self, info: &ComponentInfo, rows: &Rows) {
        let rewrites = self.shown.rewrites;
        let withheld = rewrites.resolve(info.type_id, &mut self.said);
        self.spoken.extend(self.said.iter().filter_map(|&(id, said)| Some((rows.position(id)?, said))));
        self.other_runs.clear();
        if withheld {
            // None but those it says otherwise of.
            for &(row, said) in &self.spoken {
                let kept = self.runs.partition_point(|run| run.end <= row);
                if !matches!(said, Said::Withheld) && self.runs.get(kept).is_some_and(|run| run.start <= row) {
                    self.other_runs.push(row..row + 1);
                }
            }
        } else {
            let mut gone =
                self.spoken.iter().filter(|(_, said)| matches!(said, Said::Withheld)).map(|&(row, _)| row).peekable();
            for run in &self.runs {
                let mut from = run.start;
                while let Some(row) = gone.next_if(|&row| row < run.end) {
                    if row >= from {
                        if row > from {
                            self.other_runs.push(from..row);
                        }
                        from = row + 1;
                    }
                }
                if from < run.end {
                    self.other_runs.push(from..run.end);
                }
            }
        }
        std::mem::swap(&mut self.runs, &mut self.other_runs);
    }

    /// Append the entities the view shows.
    fn entities(&mut self, world: &World, out: &Out, section: &mut Vec<u8>) {
        kept_rows(world.entities.rows(), &out.hidden_ranks, &mut self.runs);
        put_id_runs(world.entities.rows(), &self.runs, section);
    }
}

impl World {
    /// What a viewer shown `shown` is sent of this world: the snapshot of the world as it sees it ([`World::shown`]).
    pub fn filtered_snapshot(&self, shown: &Shown<'_>) -> Snapshot {
        let (out, mut cutter) = (Out::of(shown), Cutter::new(self, shown));
        let mut bytes = Vec::with_capacity(4096);
        bytes.extend_from_slice(&header(self));
        cutter.entities(self, &out, &mut bytes);
        bytes.extend_from_slice(&(self.columns.len() as u32).to_le_bytes());
        for (at, (info, column)) in self.schema.components().iter().zip(&self.columns).enumerate() {
            cutter.column(at, info, &**column, &out, &mut bytes);
        }
        Snapshot::from_bytes(bytes)
    }

    /// This world's snapshot without `ids` (ascending, each once): every component of every other entity, those nobody
    /// is ever sent among them.
    pub fn snapshot_without(&self, ids: &[EntityId]) -> Snapshot {
        let (mut out, mut runs) = (Ranks::default(), Vec::new());
        out.rank(ids);
        let mut bytes = Vec::with_capacity(4096);
        bytes.extend_from_slice(&header(self));
        kept_rows(self.entities.rows(), &out, &mut runs);
        put_id_runs(self.entities.rows(), &runs, &mut bytes);
        bytes.extend_from_slice(&(self.columns.len() as u32).to_le_bytes());
        for (info, column) in self.schema.components().iter().zip(&self.columns) {
            kept_rows(column.rows(), &out, &mut runs);
            put_runs(info, &**column, &runs, &mut bytes);
        }
        Snapshot::from_bytes(bytes)
    }

    /// [`World::filtered_snapshot`], the same bytes, made with what `cache` kept of the last snapshot it made (the same
    /// client's view, a few ticks ago): a column whose contents have not changed since (its stamp), whose rows this view
    /// shows as that one did and none of whose entities was left out then and is not now, or the other way round, is
    /// copied from the cache instead of cut. What a snapshot costs then follows what changed, not what there is.
    pub fn cached_snapshot(&self, shown: &Shown<'_>, cache: &mut ViewCache) -> Snapshot {
        self.shared_snapshot(shown, None, cache)
    }

    /// Bring `cache` up to `shown` of the world as it is now without making a snapshot of it: every column cut that
    /// [`World::cached_snapshot`] would cut. For a cache kept for several views at once: what a group of clients are
    /// shown alike, cut once and then lent to each of them ([`World::shared_snapshot`]).
    pub fn view_sections(&self, shown: &Shown<'_>, cache: &mut ViewCache) {
        self.refresh(shown, None, cache);
        // No snapshot was made: the marks of the last one made, if any, are let go.
        cache.marked = None;
    }

    /// [`World::cached_snapshot`], the same bytes, taking from `shared` (a cache another view brought up to this world:
    /// [`World::view_sections`]) every column it holds as this view would cut it: the column is as it was when `shared`
    /// kept it (its stamp), both views show its rows alike, and none of its entities is left out by one of them alone.
    /// Those columns are neither cut nor kept in `cache`; the others (what this view alone is shown) are, as ever. So the
    /// clients of one group cost one cutting of what they share, and each its own of the little that is its alone. A
    /// `shared` that fits nowhere changes nothing.
    ///
    /// The snapshot's marks ([`ViewCache::take_marks`]) are `cache`'s to give, as ever: a section
    /// taken from `shared` is marked with the token `shared` has for it.
    pub fn shared_snapshot(&self, shown: &Shown<'_>, shared: Option<&ViewCache>, cache: &mut ViewCache) -> Snapshot {
        self.refresh(shown, shared, cache);
        // Each section from where it is: the shared cache's where it lends it, with the token it has for it there, and
        // this cache's own otherwise.
        let entities = shared.filter(|_| cache.entities.lent).map_or(&cache.entities, |shared| &shared.entities);
        let columns = cache.columns.iter().enumerate().map(|(at, kept)| match shared.filter(|_| kept.lent) {
            Some(shared) => &shared.columns[at],
            None => kept,
        });
        let size = HEADER + entities.section.len() + 4 + columns.clone().map(|kept| kept.section.len()).sum::<usize>();
        let mut out = Vec::with_capacity(size);
        let header = header(self);
        cache.marked = Some(header);
        out.extend_from_slice(&header);
        out.extend_from_slice(&entities.section);
        cache.marks.clear();
        cache.marks.reserve_exact(1 + cache.columns.len());
        cache.marks.push(SectionMark { end: out.len(), token: entities.token });
        out.extend_from_slice(&(self.columns.len() as u32).to_le_bytes());
        for kept in columns {
            out.extend_from_slice(&kept.section);
            cache.marks.push(SectionMark { end: out.len(), token: kept.token });
        }
        debug_assert!(cache.marks.iter().all(|mark| mark.token != 0), "a section of a cached view has no token");
        let out = Snapshot::from_bytes(out);
        debug_assert_eq!(out, self.filtered_snapshot(shown), "a cached view differs from a fresh one");
        out
    }

    /// Bring `cache` up to `shown` of the world as it is now: every section either lent by `shared` or kept, cut anew
    /// (under a new token) where what was kept no longer holds.
    fn refresh(&self, shown: &Shown<'_>, shared: Option<&ViewCache>, cache: &mut ViewCache) {
        let components = self.schema.components();
        let fingerprint = self.schema.fingerprint();
        if cache.fingerprint != fingerprint || cache.columns.len() != components.len() {
            *cache = ViewCache { fingerprint, ..ViewCache::default() };
            cache.columns.resize_with(components.len(), Kept::default);
        }
        let shared = shared.filter(|s| s.fingerprint == fingerprint && s.columns.len() == components.len());
        cache.turned.between(&cache.out, shown);
        if let Some(shared) = shared {
            cache.apart.between(&shared.out, shown);
        }
        cache.out.follow(shown);
        let mut cutter = Cutter::new(self, shown);

        let (rows, stamp) = (self.entities.rows(), self.entities.stamp());
        let kept = &mut cache.entities;
        kept.lent = false;
        if shared.is_some_and(|s| s.entities.stamp == stamp) && !holds_any(rows, &cache.apart.hidden) {
            kept.lend();
        } else if kept.stamp != stamp || holds_any(rows, &cache.turned.hidden) {
            cutter.entities(self, &cache.out, kept.anew(stamp));
        }

        (cache.reused, cache.cut) = (0, 0);
        for (at, ((info, column), kept)) in components.iter().zip(&self.columns).zip(&mut cache.columns).enumerate() {
            // Nobody is sent a row of some, whatever changes in them.
            let stamp = if info.view == View::Never { u64::MAX } else { column.stamp() };
            cutter.key(at, info, &cache.out, &mut cache.key);
            // An owner-only column's key says whose row is shown, whoever is out.
            let by_row = info.view != View::Never && cutter.owner(info, &cache.out).is_none();
            let alike = |other: &Kept, turned: &Turned| {
                other.stamp == stamp && other.key == cache.key && !(by_row && turned.in_column(info, column.rows()))
            };
            kept.lent = false;
            if shared.is_some_and(|s| alike(&s.columns[at], &cache.apart)) {
                kept.lend();
                cache.reused += 1;
            } else if alike(kept, &cache.turned) {
                cache.reused += 1;
            } else {
                cutter.column(at, info, &**column, &cache.out, kept.anew(stamp));
                std::mem::swap(&mut kept.key, &mut cache.key);
                cache.cut += 1;
            }
        }
    }
}
