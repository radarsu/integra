//! **Mirrors**: a table one partition keeps and others keep a copy of, sent in pages.
//!
//! One place is the authority over a table (a registry, a map's roads, a board) and other places
//! keep a copy of it, which it brings up to date by sending it again: whole, in pages, each a range
//! of its rows by key that replaces the same range of the copy. A kind of table is a [`Mirror`]: its
//! rows as they go (each with its key, a number that orders them), and what every page carries
//! beside them (its head: the table's serial, say). It is registered with
//! [`Rules::mirror`](crate::Rules::mirror), and sent to a place with [`World::sweep`]: one **lap**,
//! every row once, from wherever the place's last lap was up to.
//!
//! - **Paged as the outbox has room.** A sweep posts nothing: it marks the place as owed a lap (an
//!   entity of its own, a [`Lap`], `View::Never`), and the outbox's `mail.pages` system, last in
//!   every tick a lap is owed, posts as many pages as the tick's letters leave room for under
//!   [`Message::MAX_PER_TICK`]: none past it, none waiting. So a sweep of every table to hundreds of
//!   places costs a write per place in the tick it is asked for, and a page per letter of room in
//!   each tick after, in the order the laps were asked for, each lap to its end before the next.
//! - **Cut by what it says.** A page holds as many rows from where it starts as fit a message
//!   ([`Message::MAX_LEN`]), as they are encoded, so a table needs no page size tuned to its
//!   worst row, and a page of short rows holds many. A page is a letter of the
//!   [`Patient`] lane, its range all it holds (`lo`, `hi`): what it says is written
//!   as it goes ([`super::messages`]), the range's rows as they are then. Rows
//!   come encoded from what the world keeps ([`World::derived`]) for the stamps of the columns
//!   they are made from ([`Mirror::Of`]): a table that did not change is encoded once for every
//!   page to every place. A range that grew past what fits between the tick its page was cut and
//!   the tick it goes (only where a driver asks late) is cut short, and says so (its `hi`): the
//!   copy keeps the rest as it had it, until the next lap.
//! - **A sweep merges.** A place owed a lap that is asked for another is owed one full lap from
//!   where its pages are up to, not two: every row it is sent after that is the newest anyway.
//! - **A copy takes a page whole** ([`Page::keep`]): every row in the page's range it held that the
//!   page does not carry is gone, every row it carries is written where it changed; a copy that
//!   keeps a newer word of its own on a row (a place that is where the row changes) says so as it
//!   takes each.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::hash::BuildHasherDefault;
use std::io::Write as _;
use std::marker::PhantomData;
use std::ops::Range;
use std::sync::{Mutex, PoisonError};

use bytemuck::{Pod, Zeroable};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_64_with_seed;

use super::{Address, Digests, LetterInfo, Patient, Prompt, channel};
use crate::component::Component;
use crate::derived::Columns;
use crate::hosting::Message;
use crate::id::EntityId;
use crate::input::{Event, TickInput};
use crate::world::World;

/// A kind of table one partition keeps and others keep a copy of (see the [module docs](self)),
/// registered with [`Rules::mirror`](crate::Rules::mirror) and sent with [`World::sweep`].
pub trait Mirror: Send + Sync + 'static {
    /// Its pages' kind on the way, a schema name like a letter's (`"game.Registry"`).
    const NAME: &'static str;
    /// A row as a page carries it. JSON.
    type Row: Serialize + DeserializeOwned;
    /// What every page carries beside its rows (the table's serial; `()` for nothing).
    type Head: Serialize + DeserializeOwned;
    /// The components the rows and the head are worked out from ([`World::stamps`]): its pages
    /// are encoded once for their stamps ([`Mirror::epoch`] too), so they must read nothing else.
    type Of: Columns;

    /// A row's key: what orders the rows and where pages cut them. Unique in the table.
    fn key(row: &Self::Row) -> u64;
    /// The rows the authority holds, as `world` has them now, in any order.
    fn rows(world: &World) -> Vec<Self::Row>;
    /// What every page carries beside its rows, as `world` has it now.
    fn head(world: &World) -> Self::Head;
    /// What else the rows are worked out from, if anything ([`Mirror::Of`]'s columns aside): a
    /// time, in whole units the rows change by. The default: nothing.
    fn epoch(_world: &World) -> u64 {
        0
    }
}

/// A place owed a lap of a mirrored table (an entity of its own in the authority's world, while it
/// is owed): which table, where, and how far its pages are. Never sent to a client.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Lap {
    /// Where its pages go.
    pub to: Address,
    /// The table: [`channel`] of its [`Mirror::NAME`].
    pub table: u64,
    /// The table and the place, hashed: what a sweep finds the lap by.
    pub digest: u64,
    /// The key its next page starts at.
    pub next: u64,
    /// The key it ends at (0: the end of the keys).
    pub stop: u64,
    /// 1 while it is still to pass the end of the keys (and start again from 0) before it stops.
    pub turn: u64,
}

impl Component for Lap {
    const NAME: &'static str = "integra.MailLap";
}

/// A page's range as its letter holds it: rows from key `lo` up to `hi` (0: to the end).
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable)]
#[repr(C)]
struct Span {
    lo: u64,
    hi: u64,
}

/// A page of mirrored table `M` as it arrived ([`Page::open`]): the rows from key `lo` up to `hi`
/// (`None`: to the end of the keys), every one the authority had there when it was written, and
/// the table's head.
pub struct Page<M: Mirror> {
    pub lo: u64,
    pub hi: Option<u64>,
    pub head: M::Head,
    pub rows: Vec<M::Row>,
}

impl<M: Mirror> fmt::Debug for Page<M>
where
    M::Head: fmt::Debug,
    M::Row: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Page").field("lo", &self.lo).field("hi", &self.hi).field("head", &self.head).field("rows", &self.rows).finish()
    }
}

impl<M: Mirror> Page<M> {
    /// The page `body` is, if it is one of `M`'s and decodes as one.
    pub fn open(body: &[u8]) -> Option<Page<M>> {
        let json = body.strip_prefix(M::NAME.as_bytes())?.strip_prefix(b"\n")?;
        let (lo, hi, head, rows) = serde_json::from_slice(json).ok()?;
        Some(Page { lo, hi, head, rows })
    }

    /// The page as it goes: its kind's name, a line break, then `[lo, hi, head, rows]` as JSON.
    /// For tools and tests that write a page by hand ([`lap`] writes a table's own).
    pub fn frame(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(M::NAME.len() + 64);
        out.extend_from_slice(M::NAME.as_bytes());
        out.push(b'\n');
        serde_json::to_writer(&mut out, &(self.lo, self.hi, &self.head, &self.rows)).expect("a page is written to memory");
        out
    }

    /// Whether `key` is in the page's range.
    pub fn holds(&self, key: u64) -> bool {
        key >= self.lo && self.hi.is_none_or(|hi| key < hi || (crate::fault!("kernel.page_holds_hi_key") && key == hi))
    }

    /// A copy takes the page: the rows of `C` (an entity each, keyed by `key`) in the page's range
    /// become what it carries. Each key in the range, carried or held, is given to `merge` with
    /// the row the page carries and the one held (one of them at least): what is held now (`None`:
    /// nothing, despawned where it was held), written only where it changed, on the entity that held
    /// that key (a new one if none did). A row out of the page's range, or carried twice, is passed
    /// over. The entity holding each carried row now, in the page's order (`None`: none).
    pub fn keep<C: Component + PartialEq>(
        &self,
        world: &mut World,
        key: impl Fn(&C) -> u64,
        mut merge: impl FnMut(Option<&M::Row>, Option<&C>) -> Option<C>,
    ) -> Vec<Option<EntityId>> {
        let mut held: BTreeMap<u64, (EntityId, C)> = BTreeMap::new();
        let mut twice: Vec<EntityId> = Vec::new();
        for (e, c) in world.iter::<C>() {
            let k = key(c);
            if !self.holds(k) {
                continue;
            }
            match held.entry(k) {
                Entry::Vacant(v) => {
                    v.insert((e, *c));
                }
                Entry::Occupied(_) => twice.push(e),
            }
        }
        for e in twice {
            world.despawn(e);
        }
        let mut carried = BTreeSet::new();
        let mut out = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            let k = M::key(row);
            if !self.holds(k) || !carried.insert(k) {
                out.push(None);
                continue;
            }
            let was = held.remove(&k);
            out.push(put(world, was, merge(Some(row), was.as_ref().map(|(_, c)| c))));
        }
        for (_, was) in held {
            let now = merge(None, Some(&was.1));
            put(world, Some(was), now);
        }
        out
    }
}

/// `now` where `was` was held (a new entity if it was not): written where it changed, despawned
/// where it is nothing.
fn put<C: Component + PartialEq>(world: &mut World, was: Option<(EntityId, C)>, now: Option<C>) -> Option<EntityId> {
    match (was, now) {
        (Some((e, c)), Some(n)) => {
            if c != n {
                world.insert(e, n);
            }
            Some(e)
        }
        (None, Some(n)) => {
            let e = world.spawn();
            world.insert(e, n);
            Some(e)
        }
        (Some((e, _)), None) => {
            world.despawn(e);
            None
        }
        (None, None) => None,
    }
}

/// The pages of mirrored table `M` among `input`'s messages ([`Event::Message`]), in the order they
/// came, each with the partition that sent it (the driver's word, never the body's). Every other
/// message is passed over without being read.
pub fn pages<'a, M: Mirror, C>(input: &'a TickInput<C>) -> impl Iterator<Item = (&'a str, Page<M>)> + 'a {
    input.events.iter().filter_map(|event| match event {
        Event::Message { from, body } => Some((from.as_str(), Page::open(body)?)),
        _ => None,
    })
}

/// Every page of one lap of `M` from its first key, as `world` would write them now: for tools and
/// tests.
pub fn lap<M: Mirror>(world: &World) -> Vec<Vec<u8>> {
    encoded::<M, _>(world, |table| {
        let mut out = Vec::new();
        let mut lo = 0;
        loop {
            let (rows, hi) = table.fit(M::NAME, lo, None);
            out.push(table.write(M::NAME, lo, rows, hi));
            match hi {
                Some(next) => lo = next,
                None => return out,
            }
        }
    })
}

/// The places a lap of `M` is owed to, in the order they go: for tools and tests.
pub fn sweeping<M: Mirror>(world: &World) -> Vec<String> {
    let table = channel(M::NAME);
    if !world.schema().letters().iter().any(|l| l.channel == table && l.cut.is_some()) {
        return Vec::new();
    }
    world.iter::<Lap>().filter(|(_, l)| l.table == table).map(|(_, l)| l.to.as_str().to_string()).collect()
}

impl World {
    /// Send mirrored table `M` to the partition named `to` (at most [`Address::LEN`] bytes): one lap,
    /// every row once, in pages that go as the outbox has room (see [`mirror`](self)), each saying
    /// its rows as they are when it goes. One still owed there becomes a full lap from where its pages
    /// are up to. Panics if `M` is not registered ([`Rules::mirror`](crate::Rules::mirror)).
    pub fn sweep<M: Mirror>(&mut self, to: &str) {
        let table = channel(M::NAME);
        assert!(
            self.schema().letters().iter().any(|l| l.channel == table && l.cut.is_some()),
            "table `{}` is swept but not registered as a mirror",
            M::NAME
        );
        let to = Address::new(to);
        let digest = xxh3_64_with_seed(&to.0, table);
        let index = self.derived::<Laps>();
        let mut index = index.0.lock().unwrap_or_else(PoisonError::into_inner);
        index.follow(self);
        let this = |l: &Lap| l.table == table && l.to == to;
        let owed = match index.by_digest.get(&digest).copied() {
            Some(e) if self.get::<Lap>(e).is_some_and(this) => Some(e),
            // Another table and place with the same digest: found the long way.
            Some(_) => self.iter::<Lap>().find(|(_, l)| this(l)).map(|(e, _)| e),
            None => None,
        };
        match owed {
            Some(e) => {
                let mut lap = *self.get::<Lap>(e).expect("found among the laps");
                (lap.stop, lap.turn) = (lap.next, 1);
                if self.get::<Lap>(e) != Some(&lap) {
                    self.insert(e, lap);
                }
            }
            None => {
                let e = self.spawn();
                self.insert(e, Lap { to, table, digest, next: 0, stop: 0, turn: 1 });
                index.by_digest.entry(digest).or_insert(e);
            }
        }
        index.stamp = self.stamp::<Lap>();
    }
}

/// The laps owed by digest, as a world keeps them ([`World::derived`]): what a sweep finds the
/// place's lap by, kept up by [`World::sweep`] and made again from the laps whenever anything else
/// changed them (the pages posted, a restore).
#[derive(Default)]
struct Laps(Mutex<LapIndex>);

#[derive(Default)]
struct LapIndex {
    /// The stamp of the laps' column it is of (0: none: no stamp is 0).
    stamp: u64,
    /// Each digest owed a lap: the first lap (by id) with it.
    by_digest: HashMap<u64, EntityId, BuildHasherDefault<Digests>>,
}

impl LapIndex {
    fn follow(&mut self, world: &World) {
        let now = world.stamp::<Lap>();
        if self.stamp == now {
            return;
        }
        self.by_digest.clear();
        for (e, lap) in world.iter::<Lap>() {
            self.by_digest.entry(lap.digest).or_insert(e);
        }
        self.stamp = now;
    }
}

/// How a page's range is cut: the key the page from `lo` (up to `limit`; `None`: the end of the
/// keys) ends at, as the table stands in `world`.
pub(crate) type Cut = fn(&World, u64, Option<u64>) -> Option<u64>;

impl LetterInfo {
    /// A mirrored table's pages as a kind of letter: patient, their range all their bytes, written
    /// as they go from the table as it is then.
    pub(crate) fn page<M: Mirror>() -> LetterInfo {
        LetterInfo {
            name: M::NAME,
            channel: channel(M::NAME),
            size: size_of::<Span>(),
            patient: true,
            merges: true,
            write: write::<M>,
            cut: Some(cut::<M>),
        }
    }
}

fn cut<M: Mirror>(world: &World, lo: u64, limit: Option<u64>) -> Option<u64> {
    encoded::<M, _>(world, |table| table.fit(M::NAME, lo, limit).1)
}

fn write<M: Mirror>(world: &World, letter: &[u8]) -> Option<Vec<u8>> {
    let span: Span = bytemuck::pod_read_unaligned(&letter[..size_of::<Span>()]);
    let limit = (span.hi != 0).then_some(span.hi);
    Some(encoded::<M, _>(world, |table| {
        let (rows, hi) = table.fit(M::NAME, span.lo, limit);
        table.write(M::NAME, span.lo, rows, hi)
    }))
}

/// The `mail.pages` system, last in every tick a lap is owed ([`Lap`]): as many pages as the
/// letters that go after this tick leave room for, from the laps in the order they were asked for,
/// each lap to its end before the next.
pub(crate) fn post_pages<C>(world: &mut World, _: &TickInput<C>) {
    let waiting = world.count::<Prompt>().min(Message::MAX_PER_TICK) + world.count::<Patient>();
    let mut room = Message::MAX_PER_TICK.saturating_sub(waiting);
    let schema = world.schema().clone();
    while room > 0 {
        let Some((e, mut lap)) = world.iter::<Lap>().next().map(|(e, l)| (e, *l)) else { return };
        let Some(cut) = schema.letters().iter().find(|l| l.channel == lap.table).and_then(|l| l.cut) else {
            world.despawn(e);
            continue;
        };
        let done = loop {
            let hi = cut(world, lap.next, (lap.turn == 0).then_some(lap.stop));
            let span = Span { lo: lap.next, hi: hi.unwrap_or(0) };
            world.post_bytes::<Patient>(lap.to, lap.table, bytemuck::bytes_of(&span), true);
            room -= 1;
            let done = match hi {
                // Past the end of the keys: from the first again, unless that is where it stops.
                None if lap.stop != 0 => {
                    (lap.next, lap.turn) = (0, 0);
                    false
                }
                None => true,
                Some(hi) if lap.turn == 0 && hi == lap.stop => true,
                Some(hi) => {
                    lap.next = hi;
                    false
                }
            };
            if done || room == 0 {
                break done;
            }
        };
        if done {
            world.despawn(e);
        } else {
            world.insert(e, lap);
        }
    }
}

/// A mirrored table's rows as its pages carry them, sorted by key, each encoded once: what the world
/// keeps of `M` ([`World::derived`]) for the stamps and epoch it was made at.
struct Encoded<M: Mirror> {
    made: Option<(<M::Of as Columns>::Stamps, u64)>,
    head: Vec<u8>,
    keys: Vec<u64>,
    /// Where each row's bytes end in `bytes` (each starts where the one before ends).
    ends: Vec<usize>,
    bytes: Vec<u8>,
    table: PhantomData<fn() -> M>,
}

struct Kept<M: Mirror>(Mutex<Encoded<M>>);

impl<M: Mirror> Default for Kept<M> {
    fn default() -> Self {
        let table = PhantomData;
        Kept(Mutex::new(Encoded { made: None, head: Vec::new(), keys: Vec::new(), ends: Vec::new(), bytes: Vec::new(), table }))
    }
}

/// `f` of `M`'s rows as `world` has them now: encoded again only where its columns' stamps or its
/// epoch moved since they last were.
fn encoded<M: Mirror, R>(world: &World, f: impl FnOnce(&Encoded<M>) -> R) -> R {
    let kept = world.derived::<Kept<M>>();
    let mut table = kept.0.lock().unwrap_or_else(PoisonError::into_inner);
    let now = (world.stamps::<M::Of>(), if crate::fault!("kernel.mirror_ignores_epoch") { 0 } else { M::epoch(world) });
    if table.made != Some(now) {
        table.encode(world);
        table.made = Some(now);
    }
    f(&table)
}

impl<M: Mirror> Encoded<M> {
    fn encode(&mut self, world: &World) {
        let mut rows = M::rows(world);
        rows.sort_by_key(M::key);
        self.head.clear();
        serde_json::to_writer(&mut self.head, &M::head(world)).expect("a head is written to memory");
        self.keys.clear();
        self.ends.clear();
        self.bytes.clear();
        for row in &rows {
            let key = M::key(row);
            if self.keys.last() == Some(&key) {
                continue;
            }
            serde_json::to_writer(&mut self.bytes, row).expect("a row is written to memory");
            self.keys.push(key);
            self.ends.push(self.bytes.len());
        }
    }

    /// Row `i`'s bytes.
    fn row(&self, i: usize) -> &[u8] {
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        &self.bytes[start..self.ends[i]]
    }

    /// The rows a page from `lo` (up to `limit`; `None`: the end of the keys) carries, as many as
    /// fit a message (one at least, if there is one), and the key it ends at (`None`: the end).
    fn fit(&self, name: &str, lo: u64, limit: Option<u64>) -> (Range<usize>, Option<u64>) {
        let from = self.keys.partition_point(|&k| k < lo);
        let to = limit.map_or(self.keys.len(), |l| self.keys.partition_point(|&k| k < l)).max(from);
        // The page's own bytes: its kind's name, a line break, `[lo,hi,head,[` and `]]`, its `hi`
        // at its longest.
        let digits = |n: u64| n.checked_ilog10().map_or(1, |d| d as usize + 1);
        let room = Message::MAX_LEN.saturating_sub(name.len() + digits(lo) + 20 + self.head.len() + 8);
        let (mut used, mut end) = (0, from);
        while end < to {
            let size = self.row(end).len() + usize::from(end > from);
            if end > from && used + size > room {
                break;
            }
            used += size;
            end += 1;
        }
        (from..end, if end < to { Some(self.keys[end]) } else { limit })
    }

    /// The page from `lo` to `hi` carrying `rows`, as it goes.
    fn write(&self, name: &str, lo: u64, rows: Range<usize>, hi: Option<u64>) -> Vec<u8> {
        let bytes = rows.clone().map(|i| self.row(i).len() + 1).sum::<usize>();
        let mut out = Vec::with_capacity(name.len() + self.head.len() + bytes + 48);
        out.extend_from_slice(name.as_bytes());
        out.push(b'\n');
        match hi {
            Some(hi) => write!(out, "[{lo},{hi},"),
            None => write!(out, "[{lo},null,"),
        }
        .expect("a page is written to memory");
        out.extend_from_slice(&self.head);
        out.extend_from_slice(b",[");
        for (n, i) in rows.enumerate() {
            if n > 0 {
                out.push(b',');
            }
            out.extend_from_slice(self.row(i));
        }
        out.extend_from_slice(b"]]");
        out
    }
}
