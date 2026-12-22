//! **Mail**: letters between partitions, kept as world state until they go.
//!
//! A partition speaks to another through its driver: after every tick a driver hosting several
//! asks each what that tick sent ([`Hosting::messages`](crate::Hosting::messages)), each a
//! [`Message`] to a partition by name, and hands it to its destination as an
//! [`Event::Message`] in the next tick. What a tick sends is world state like anything else the
//! rules write, so a replay, a fork and a snapshot send what the original did. The kernel keeps it:
//! one **outbox** per world, which every feature posts to, so none keeps letters, a budget or a
//! sweep of its own.
//!
//! **A letter is a kind of its own** ([`Letter`]): plain data (its name is the letter's kind on
//! the way, its bytes what the letter needs to say what it says; they ride in the outbox's lane, so
//! a kind adds no column to a world), registered with [`Rules::letter`](crate::Rules::letter) (so a
//! new kind needs no line anywhere else) and posted with [`World::send`] to a partition by name.
//! What it says (its [`Letter::Body`]) is written **as it goes**, from the world as it is then
//! ([`Letter::body`]): a letter that waits (below) says the newest state, not the one it was posted
//! in, and the outbox holds a few bytes a letter rather than its body. Bodies are JSON, after the
//! letter's kind and a line break ([`frame`]), so whoever reads one reads only its own kind and
//! decodes it once ([`received`]); a body that is not of a kind, or does not decode as it, is no
//! letter of it.
//!
//! **Pacing.** A driver delivers at most [`Message::MAX_PER_TICK`] messages a partition sends in
//! one tick. The outbox never asks for more: after each tick go the letters posted before it
//! ends, in the order posted, up to that many; the rest wait for the next tick, in order, none
//! dropped. A letter of a **patient** kind ([`Letter::PATIENT`]: a page of a table other places
//! keep a copy of, which they have heard recently) goes only in what room the others leave, so a
//! sweep of hundreds of pages never holds up a letter that says something new. A letter that went
//! is gone from the world in the next tick (the `mail` system, first in every schedule with a
//! letter registered); a driver that never asks (a single world, a replay) changes nothing.
//!
//! **A copy merges.** A letter posted while one of the same kind, to the same place and with the
//! same bytes still waits is not posted again ([`Letter::MERGES`], the default): it would say the
//! same when it goes, as the one waiting will. So a report written twice in a tick goes once, and
//! a sweep begun while the last one is still going out costs only the pages that one does not
//! hold. A kind whose letters are events, each to be counted, opts out. The waiting letters are
//! found by an index the world keeps ([`World::derived`]), checked against the outbox's columns'
//! stamps and kept up as letters are posted and go: a post costs a hash and a lookup, however many
//! wait.
//!
//! **A table others keep a copy of** is a [`Mirror`] ([`mirror`]): sent to a place with
//! [`World::sweep`], in pages the outbox posts as it has room, each cut by what its rows say.

pub mod mirror;

pub use mirror::{Lap, Mirror, Page, lap, pages, sweeping};
pub(crate) use mirror::post_pages;

use std::collections::HashMap;
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Mutex, PoisonError};

use bytemuck::{Pod, Zeroable};
use integra_math::hash::fnv64;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_64_with_seed;

use crate::component::Component;
use crate::hosting::Message;
use crate::id::EntityId;
use crate::input::{Event, TickInput};
use crate::world::World;

/// A kind of letter (see the [module docs](self)): plain data a feature posts to other partitions
/// ([`World::send`]) and registers with [`Rules::letter`](crate::Rules::letter). Its bytes ride in
/// the outbox's lane ([`Prompt`] or [`Patient`]), so a kind adds no column to a world.
pub trait Letter: Pod + Send + Sync + 'static {
    /// Its kind on the way, a schema name like a component's (`"game.Report"`): what a body says it
    /// is ([`frame`]), and what a reader picks its letters by.
    const NAME: &'static str;
    /// What it says on the way: what [`Letter::body`] writes and its reader decodes
    /// ([`received`]). JSON.
    type Body: Serialize + DeserializeOwned;
    /// Whether it goes only in what room the tick's other letters leave (a page of a table other
    /// places keep a copy of): it waits behind every letter of a kind that is not, however long
    /// before them it was posted. At most [`Patient::BYTES`] bytes; another kind at most
    /// [`Prompt::BYTES`].
    const PATIENT: bool = false;
    /// Whether a letter posted while a copy of it (the same bytes, to the same place) still waits
    /// is not posted again: what it says is written as it goes, so the one waiting says it. A
    /// kind whose letters are events each to be counted opts out.
    const MERGES: bool = true;

    /// What it says, written as it goes ([`Hosting::messages`](crate::Hosting::messages)), from
    /// the world as it is then. `None`: it has nothing to say now, and goes no more.
    fn body(&self, world: &World) -> Option<Self::Body>;
}

/// A partition's name as a letter is addressed to it: at most [`Address::LEN`] bytes of UTF-8,
/// the rest zero. Written as a JSON string.
#[derive(Clone, Copy, PartialEq, Eq, Pod, Zeroable)]
#[repr(transparent)]
pub struct Address(pub [u8; Address::LEN]);

impl Address {
    /// The longest name a letter is addressed to, bytes.
    pub const LEN: usize = 64;

    /// `name` as an address. Panics on a name longer than [`Address::LEN`] or holding a zero
    /// byte: partition names are the rules' own, so either is a programming error.
    pub fn new(name: &str) -> Address {
        assert!(
            name.len() <= Address::LEN && !name.as_bytes().contains(&0),
            "a letter is addressed to `{name}`: a partition's name is at most {} bytes, without zeros",
            Address::LEN
        );
        let mut bytes = [0; Address::LEN];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        Address(bytes)
    }

    /// The name.
    pub fn as_str(&self) -> &str {
        let len = self.0.iter().position(|&b| b == 0).unwrap_or(Address::LEN);
        std::str::from_utf8(&self.0[..len]).unwrap_or("")
    }
}

impl Default for Address {
    fn default() -> Self {
        Address::zeroed()
    }
}

impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl Serialize for Address {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Address {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        if name.len() > Address::LEN || name.as_bytes().contains(&0) {
            return Err(serde::de::Error::custom(format!("`{name}` is no partition's name")));
        }
        Ok(Address::new(&name))
    }
}

/// A letter's own bytes as its lane keeps them, `N` at most, the rest zero. Written as a JSON array
/// of bytes.
#[derive(Clone, Copy, PartialEq, Eq, Pod, Zeroable)]
#[repr(transparent)]
pub struct Bytes<const N: usize>(pub [u8; N]);

impl<const N: usize> Default for Bytes<N> {
    fn default() -> Self {
        Bytes([0; N])
    }
}

impl<const N: usize> fmt::Debug for Bytes<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let used = self.0.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        fmt::Debug::fmt(&self.0[..used], f)
    }
}

impl<const N: usize> Serialize for Bytes<N> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.as_slice().serialize(s)
    }
}

impl<'de, const N: usize> Deserialize<'de> for Bytes<N> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let bytes = Vec::<u8>::deserialize(d)?;
        if bytes.len() > N {
            return Err(serde::de::Error::custom(format!("{} bytes do not fit a letter of {N}", bytes.len())));
        }
        let mut out = [0; N];
        out[..bytes.len()].copy_from_slice(&bytes);
        Ok(Bytes(out))
    }
}

/// A lane of the outbox: what it keeps of each letter waiting in it (an entity of its own).
trait Lane: Component {
    fn new(to: Address, channel: u64, digest: u64, posted: u64, letter: &[u8]) -> Self;
    fn waiting(&self) -> Waiting<'_>;
}

/// A letter waiting, as either lane keeps it.
struct Waiting<'a> {
    to: &'a Address,
    channel: u64,
    digest: u64,
    posted: u64,
    letter: &'a [u8],
}

macro_rules! lane {
    ($(#[$doc:meta])* $lane:ident, $name:literal, $bytes:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
        #[repr(C)]
        pub struct $lane {
            /// Where it goes.
            pub to: Address,
            /// Its kind: [`channel`] of its [`Letter::NAME`].
            pub channel: u64,
            /// What it is, hashed (its kind, where it goes and its bytes): what a copy is found by.
            pub digest: u64,
            /// The tick it was posted in.
            pub posted: u64,
            /// The letter's own bytes.
            pub letter: Bytes<$bytes>,
        }

        impl Component for $lane {
            const NAME: &'static str = $name;
        }

        impl $lane {
            /// The most bytes a letter in this lane has.
            pub const BYTES: usize = $bytes;
        }

        impl Lane for $lane {
            fn new(to: Address, channel: u64, digest: u64, posted: u64, letter: &[u8]) -> Self {
                let mut bytes = [0; $bytes];
                bytes[..letter.len()].copy_from_slice(letter);
                $lane { to, channel, digest, posted, letter: Bytes(bytes) }
            }

            fn waiting(&self) -> Waiting<'_> {
                let (channel, digest, posted) = (self.channel, self.digest, self.posted);
                Waiting { to: &self.to, channel, digest, posted, letter: &self.letter.0 }
            }
        }
    };
}

lane!(
    /// The outbox's lane of letters of kinds that are not patient ([`Letter::PATIENT`]): an entity
    /// for each, in the order posted (entity ids only grow). Never sent to a client.
    Prompt,
    "integra.MailPrompt",
    192
);

lane!(
    /// The outbox's lane of letters of patient kinds ([`Letter::PATIENT`], pages): they go in what
    /// room [`Prompt`]'s leave a tick. Small, as a sweep posts thousands. Never sent to a client.
    Patient,
    "integra.MailPatient",
    16
);

/// A kind of letter's channel: its name, hashed (what a lane names it by, the same in every build
/// that names it the same).
pub const fn channel(name: &str) -> u64 {
    fnv64(name.as_bytes())
}

/// What a schema knows of a kind of letter ([`SchemaBuilder::letter`](crate::SchemaBuilder::letter)).
pub struct LetterInfo {
    pub name: &'static str,
    pub channel: u64,
    pub size: usize,
    pub patient: bool,
    pub merges: bool,
    /// The letter of these bytes as it goes: its body framed ([`frame`]), if it says anything.
    write: fn(&World, &[u8]) -> Option<Vec<u8>>,
    /// For a mirrored table's pages ([`Mirror`]): how its pages are cut.
    pub(crate) cut: Option<mirror::Cut>,
}

impl LetterInfo {
    pub(crate) fn of<L: Letter>() -> LetterInfo {
        let size = size_of::<L>();
        let room = if L::PATIENT { Patient::BYTES } else { Prompt::BYTES };
        assert!(size <= room, "letter `{}` is {size} bytes: its lane holds {room}", L::NAME);
        let (name, channel, patient, merges) = (L::NAME, channel(L::NAME), L::PATIENT, L::MERGES);
        LetterInfo { name, channel, size, patient, merges, write: write::<L>, cut: None }
    }

    /// Whether it is a mirrored table's pages ([`Mirror`]).
    pub fn is_page(&self) -> bool {
        self.cut.is_some()
    }
}

/// Letter `L` out of the bytes its lane keeps.
fn read<L: Letter>(letter: &[u8]) -> L {
    bytemuck::pod_read_unaligned(&letter[..size_of::<L>()])
}

fn write<L: Letter>(world: &World, letter: &[u8]) -> Option<Vec<u8>> {
    Some(frame::<L>(&read::<L>(letter).body(world)?))
}

/// A body of kind `L` saying `what`, as [`Hosting::messages`](crate::Hosting::messages) sends
/// it: the kind's name, a line break, then `what` as JSON. For tools and tests that write a
/// letter by hand.
pub fn frame<L: Letter>(what: &L::Body) -> Vec<u8> {
    let mut out = Vec::with_capacity(L::NAME.len() + 64);
    out.extend_from_slice(L::NAME.as_bytes());
    out.push(b'\n');
    serde_json::to_writer(&mut out, what).expect("a letter's body is written to memory");
    out
}

/// What `body` says if it is a letter of kind `L` ([`frame`]): `None` for another kind's, or one
/// that does not decode as this kind's.
pub fn open<L: Letter>(body: &[u8]) -> Option<L::Body> {
    let json = body.strip_prefix(L::NAME.as_bytes())?.strip_prefix(b"\n")?;
    serde_json::from_slice(json).ok()
}

/// The kind of letter `body` is ([`frame`]), by its name: for tools and tests.
pub fn kind_of(body: &[u8]) -> Option<&str> {
    let end = body.iter().position(|&b| b == b'\n')?;
    std::str::from_utf8(&body[..end]).ok()
}

/// The letters of kind `L` among `input`'s messages ([`Event::Message`]), in the order they
/// came, each with the partition that sent it (the driver's word, never the body's) and what it
/// says, decoded once. Every other message is passed over without being read.
pub fn received<'a, L: Letter, C>(input: &'a TickInput<C>) -> impl Iterator<Item = (&'a str, L::Body)> + 'a {
    input.events.iter().filter_map(|event| match event {
        Event::Message { from, body } => Some((from.as_str(), open::<L>(body)?)),
        _ => None,
    })
}

/// Every letter of lane `Ln` waiting, in the order posted.
fn lane<Ln: Lane>(world: &World) -> impl Iterator<Item = (EntityId, Waiting<'_>)> {
    world.iter::<Ln>().map(|(e, l)| (e, l.waiting()))
}

/// The letters that go after the tick `world` last stepped, in the order they go: those of the
/// [`Prompt`] lane posted before it ended, in the order posted, up to [`Message::MAX_PER_TICK`];
/// then the [`Patient`] lane's in the room left.
fn going(world: &World) -> impl Iterator<Item = (EntityId, Waiting<'_>)> {
    let before = world.tick() + u64::from(crate::fault!("kernel.mail_sends_letters_of_open_tick"));
    let prompt: Vec<(EntityId, Waiting<'_>)> =
        lane::<Prompt>(world).take_while(|(_, l)| l.posted < before).take(Message::MAX_PER_TICK).collect();
    let room = Message::MAX_PER_TICK - prompt.len() * usize::from(!crate::fault!("kernel.patient_letters_ignore_room"));
    let patient = lane::<Patient>(world).take_while(move |(_, l)| l.posted < before);
    prompt.into_iter().chain(patient.take(room))
}

/// What the last tick sent: the letters that go now, each written as it goes from the world as it
/// is ([`Letter::body`]; one that says nothing is left out), to its partition. What
/// [`Hosting::messages`](crate::Hosting::messages) is unless a game says otherwise.
pub fn messages(world: &World) -> Vec<Message> {
    let letters = world.schema().letters();
    if letters.is_empty() {
        return Vec::new();
    }
    going(world)
        .filter_map(|(_, waiting)| {
            let info = letters.iter().find(|l| l.channel == waiting.channel)?;
            Some(Message { to: waiting.to.as_str().to_string(), body: (info.write)(world, waiting.letter)? })
        })
        .collect()
}

/// How many letters wait in `world`'s outbox (those that go after this tick among them).
pub fn waiting(world: &World) -> usize {
    if world.schema().letters().is_empty() {
        return 0;
    }
    world.count::<Prompt>() + world.count::<Patient>()
}

/// Every letter of kind `L` waiting in `world`'s outbox, in the order posted: where it goes, and
/// the letter. For tools and tests.
pub fn queued<L: Letter>(world: &World) -> Vec<(String, L)> {
    let channel = channel(L::NAME);
    let mine = |(_, l): (EntityId, Waiting<'_>)| (l.channel == channel).then(|| (l.to.as_str().to_string(), read(l.letter)));
    if L::PATIENT { lane::<Patient>(world).filter_map(mine).collect() } else { lane::<Prompt>(world).filter_map(mine).collect() }
}

/// The `mail` system, first in every tick of a schedule with a letter registered
/// ([`Rules::letter`](crate::Rules::letter)): the letters that went after the last tick are gone.
pub(crate) fn went<C>(world: &mut World, _: &TickInput<C>) {
    let gone: Vec<(EntityId, u64)> = going(world).map(|(e, l)| (e, l.digest)).collect();
    take_back(world, &gone);
}

/// Letters `gone` (each with its digest) are gone from the outbox, and from its index.
fn take_back(world: &mut World, gone: &[(EntityId, u64)]) {
    if gone.is_empty() {
        return;
    }
    let index = world.derived::<Posted>();
    let mut index = index.0.lock().unwrap_or_else(PoisonError::into_inner);
    let current = index.stamps == stamps(world);
    for &(e, digest) in gone {
        world.despawn(e);
        if current {
            index.forget(digest, e);
        }
    }
    if current && index.stamps != [0; 2] {
        index.stamps = stamps(world);
    }
}

impl World {
    /// Post `letter` to the partition named `to` (at most [`Address::LEN`] bytes): it goes after
    /// this tick ends, or as soon after as there is room ([`Message::MAX_PER_TICK`] a tick), saying
    /// what [`Letter::body`] writes as it goes (see [`mail`](self)). Whether it was posted: not
    /// when a copy of it still waits ([`Letter::MERGES`]), which says what it would. Panics if no
    /// kind of letter is in the schema.
    pub fn send<L: Letter>(&mut self, to: &str, letter: L) -> bool {
        let (to, channel, bytes) = (Address::new(to), channel(L::NAME), bytemuck::bytes_of(&letter));
        if L::PATIENT {
            self.post_bytes::<Patient>(to, channel, bytes, L::MERGES)
        } else {
            self.post_bytes::<Prompt>(to, channel, bytes, L::MERGES)
        }
    }

    /// Post the letter of kind `channel` with these bytes to `to` in lane `Ln` (see [`World::send`]).
    fn post_bytes<Ln: Lane>(&mut self, to: Address, channel: u64, bytes: &[u8], merges: bool) -> bool {
        let digest = xxh3_64_with_seed(bytes, xxh3_64_with_seed(&to.0, channel));
        let index = self.derived::<Posted>();
        let mut index = index.0.lock().unwrap_or_else(PoisonError::into_inner);
        index.follow(self);
        let same = |held: &Ln| {
            let held = held.waiting();
            held.channel == channel && *held.to == to && held.letter[..bytes.len()] == *bytes
        };
        if merges && index.first(digest).and_then(|e| self.get::<Ln>(e)).is_some_and(same) {
            return false;
        }
        let e = self.spawn();
        self.insert(e, Ln::new(to, channel, digest, self.tick(), bytes));
        index.add(digest, e);
        index.stamps = stamps(self);
        true
    }

    /// Take back every letter of kind `L` still waiting that `which` picks (one about something
    /// that is gone now): it goes no more. How many were taken back.
    pub fn withdraw<L: Letter>(&mut self, which: impl Fn(&L) -> bool) -> usize {
        let channel = channel(L::NAME);
        let pick = |(e, l): (EntityId, Waiting<'_>)| (l.channel == channel && which(&read(l.letter))).then_some((e, l.digest));
        let taken: Vec<(EntityId, u64)> = if L::PATIENT {
            lane::<Patient>(self).filter_map(pick).collect()
        } else {
            lane::<Prompt>(self).filter_map(pick).collect()
        };
        take_back(self, &taken);
        taken.len()
    }
}

/// The stamps of the outbox's two lanes.
fn stamps(world: &World) -> [u64; 2] {
    [world.stamp::<Prompt>(), world.stamp::<Patient>()]
}

/// Hashes a digest, already a hash, as itself.
#[derive(Default)]
struct Digests(u64);

impl Hasher for Digests {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.rotate_left(8) ^ b as u64;
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// The waiting letters by digest, as a world keeps them ([`World::derived`]): what a post looks a
/// copy up in. Kept for the lanes' stamps it was made at, and kept up by [`World::send`] and the
/// `mail` system as they change the lanes; made again from the lanes whenever anything else did
/// (a restore, a fork's first post). So it says what a scan of the lanes in id order does.
#[derive(Default)]
struct Posted(Mutex<Index>);

#[derive(Default)]
struct Index {
    /// The lanes' stamps it is of (`[0, 0]`: none: no stamp is 0).
    stamps: [u64; 2],
    /// Each digest waiting: the first letter (by id) with it, and how many have it.
    by_digest: HashMap<u64, (EntityId, u32), BuildHasherDefault<Digests>>,
}

impl Index {
    /// Made again from `world`'s lanes, unless it is of them already.
    fn follow(&mut self, world: &World) {
        let now = stamps(world);
        if self.stamps == now {
            return;
        }
        self.by_digest.clear();
        let prompt = lane::<Prompt>(world).map(|(e, l)| (e, l.digest));
        let patient = lane::<Patient>(world).map(|(e, l)| (e, l.digest));
        for (e, digest) in prompt.chain(patient) {
            let entry = self.by_digest.entry(digest).or_insert((e, 0));
            entry.0 = entry.0.min(e);
            entry.1 += 1;
        }
        self.stamps = now;
    }

    fn first(&self, digest: u64) -> Option<EntityId> {
        self.by_digest.get(&digest).map(|&(e, _)| e)
    }

    /// Letter `e`, newer than any, posted with `digest`.
    fn add(&mut self, digest: u64, e: EntityId) {
        self.by_digest.entry(digest).or_insert((e, 0)).1 += 1;
    }

    /// Letter `e`, with `digest`, went. Where another with its digest still waits and `e` was the
    /// first, the next is not known here: made again when next asked.
    fn forget(&mut self, digest: u64, e: EntityId) {
        let Some(entry) = self.by_digest.get_mut(&digest) else { return };
        entry.1 -= 1;
        if entry.1 == 0 {
            self.by_digest.remove(&digest);
        } else if entry.0 == e {
            self.stamps = [0; 2];
        }
    }
}
