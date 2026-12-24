//! Builds by what they answer: work a client would otherwise do again and again (a map made, a
//! town's chunk dressed and lit, a square of the ground grown), each a pure function of its
//! question ([`Recipe::order`]) and of the build that does it, so its answer is named by both
//! (its content key: [`content_key`], 128 bits of xxh3 over the build's [`identity`] and the
//! question) and had from wherever it is nearest:
//!
//! ```text
//! memory   the answers this page had lately (an LRU within MEMORY_CAP)     at once
//! store    the page's store, kept between visits (IndexedDB: store::Store)  off the page's thread
//! server   built ahead for everyone by the game's builder (/built/<build>/<key>, each group's list
//!          of them first: <listing>.keys)                                   one request
//! worker   built on the page's workers (pool::Workers)                      as long as it takes
//! page     built here, where no worker can be had (and a headless client)  on the page's thread
//! ```
//!
//! **Coalescing.** Asked under several keys (two scenes, a key asked again in another round),
//! the same question is answered once: every asker waiting on it is handed the answer.
//!
//! **The race with patience.** A lookup in the store answers off the page's thread, mostly in
//! milliseconds; building takes from milliseconds to seconds. A build waiting for its lookup is
//! held back from the workers only a little ([`Recipe::patience`], a share of what building it
//! takes): past that it is handed to a worker anyway, and whichever answer comes first is taken
//! (the other cancelled, or dropped when it comes). What the server lists is fetched, never built,
//! once the store has missed it; a group's list holds its builds back at most
//! [`LISTING_PATIENCE`] while it comes, and one that listed nothing is asked again after
//! [`UNLISTED_MS`].
//!
//! **Building on another's answer.** A build may build on a worker's state that another build's
//! answer makes quickly ([`Recipe::after`]: a town's chunk on its map, made from the map's start):
//! while that build is asked and not answered, it waits for it; a worker not holding that state
//! yet ([`pool::Affinity`]) is handed the answer to start from. The last such answer is kept for
//! that, and looked up in the store when it is not at hand.
//!
//! **Kept.** What a worker built or the server sent is kept in the store, if the recipe says
//! ([`Recipe::kept`]: not what is quicker to build than to look up), within the store's cap
//! (`store::Index::room`: other builds' first, then the least recently used). The store's keys
//! name the build, so nothing an older build kept is ever read: there is nothing to migrate.
//!
//! **What each build cost** goes to the open load (`loads::job`): its kind and where it came from.
//!
//! **Replays.** Whether an answer is had is tapped where it is taken ([`Builds::take`],
//! `journal::tap` under the [`Config::tap`] name): a headless client replaying a browser's journal
//! builds it there and then, as the browser had it, so the replay stays deterministic. A headless
//! client keeps no store and asks no server: it builds when it takes ([`Builds::serve`] stands in
//! for a server's answers in a benchmark).
//!
//! The policy ([`Cache`]) is plain data, the same everywhere and tested natively: it says what
//! to do as [`Effect`]s, which the browser's glue does (`Builds`, wasm32).

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::loads::{self, Source};
use crate::pool::{Affinity, Bounds};

/// The most the memory layer keeps, bytes.
pub const MEMORY_CAP: u64 = 32 << 20;

/// An answer larger than this share of [`MEMORY_CAP`] is not kept in memory.
pub const MEMORY_LARGEST: u64 = MEMORY_CAP / 4;

/// How long builds of a group wait for its list of what the server built, ms: one small request,
/// once per group.
pub const LISTING_PATIENCE: f64 = 300.0;

/// How long a group the server listed nothing for is taken to have nothing there, ms: its builder
/// may have built it since, so it is asked again.
pub const UNLISTED_MS: f64 = 60_000.0;

/// The identity of a client's build, for the keys its answers are named by: its code (`code`, the
/// content-hashed file name of its WebAssembly, which changes with any change to it and is the
/// same wherever the page is served from, so a server's builder names it alike) and its data (each
/// part installed, with its fingerprint: `integra_data::Pack::fingerprint`). Two builds share it
/// only if they would build alike.
pub fn identity<'a>(code: &str, parts: impl IntoIterator<Item = (&'a str, u64)>) -> String {
    let mut parts: Vec<_> = parts.into_iter().collect();
    parts.sort_unstable();
    let parts: Vec<String> = parts.iter().map(|(part, f)| format!("{part}:{f:016x}")).collect();
    format!("{code} {}", parts.join(" "))
}

/// The key the answer to `order` is named by, for the build `identity`: in memory, in the store
/// and on the server.
pub fn content_key(identity: &str, order: &[u8]) -> String {
    crate::store::key(identity, order)
}

/// The name of the folder a server keeps what its builder built for the build `identity` in
/// (`/built/<name>/`): 16 hex digits of its key.
pub fn build_name(identity: &str) -> String {
    crate::store::key(identity, b"")[..16].to_owned()
}

/// The name of the list of what the server's builder built for the group `group` (a recipe's
/// [`Recipe::group`]), for the build `identity` (`/built/<build>/<name>.keys`: a content key a
/// line), written once every build of the group is.
pub fn listing_key(identity: &str, group: &[u8]) -> String {
    let mut question = b"listing\0".to_vec();
    question.extend_from_slice(group);
    content_key(identity, &question)
}

/// A build asked of a [`Builds`]: what it is, and how its answer is had.
pub trait Recipe {
    /// What kind of build it is, as a load's record counts builds (`loads::job`).
    fn kind(&self) -> &'static str;
    /// Its question, encoded: what a worker is handed and what its answer is named by.
    fn order(&self) -> Vec<u8>;
    /// The longest a lookup in the store may hold it back from a free worker, ms.
    fn patience(&self) -> f64 {
        0.0
    }
    /// Whether its answer is kept in the store between visits.
    fn kept(&self) -> bool {
        true
    }
    /// The group a server's builder lists it in (a world's map, encoded), if it builds such.
    fn group(&self) -> Option<Vec<u8>> {
        None
    }
    /// What its worker builds on, and the order of the build whose answer makes that quickly
    /// (see the module's docs).
    fn after(&self) -> Option<(Affinity, Vec<u8>)> {
        None
    }
}

/// How a build is asked of the policy ([`Cache::ask`]): its recipe worked out.
#[derive(Clone, Debug)]
pub struct Spec {
    pub kind: &'static str,
    /// Its content key ([`content_key`]).
    pub content: String,
    /// Its order, as a worker is handed it.
    pub input: Rc<Vec<u8>>,
    pub patience: f64,
    /// Kept in the store (if there is one).
    pub kept: bool,
    /// Its group's listing key ([`listing_key`]), if a server may have built it.
    pub group: Option<String>,
    /// What it builds on, and the content key of the build making that.
    pub after: Option<(Affinity, String)>,
    pub priority: f64,
}

/// What the policy asks its glue to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Look the answer named by this content key up in the store.
    Look(String),
    /// Look up a build's answer that workers start from (for this affinity), for them to have.
    Peek(Affinity, String),
    /// Fetch the server's list for this group listing key.
    List(String),
    /// Fetch this answer from the server.
    Fetch(String),
    /// Build it on a worker.
    Compute { content: String, input: Rc<Vec<u8>>, priority: f64, affinity: Option<Affinity>, extra: Option<Rc<Vec<u8>>> },
    /// No longer build it (it was had otherwise, or nobody waits).
    Cancel(String),
    /// Build it at this priority.
    Prioritise(String, f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Lookup {
    None,
    Pending { since: f64 },
    Missed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Served {
    No,
    Asking { since: f64 },
    Listed,
    Fetching,
}

#[derive(Clone, Debug, PartialEq)]
enum Listing {
    Asking { since: f64 },
    Has(BTreeSet<String>),
    Not { at: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Building {
    /// Not yet.
    No,
    /// Handed to the workers.
    Worker,
    /// No worker can: built on the page when it is taken.
    Page,
}

#[derive(Debug)]
struct Entry {
    spec: Spec,
    /// Who waits for it, at what priority each.
    waiters: BTreeMap<String, f64>,
    lookup: Lookup,
    served: Served,
    building: Building,
}

impl Entry {
    fn priority(&self) -> f64 {
        self.waiters.values().copied().fold(f64::INFINITY, f64::min)
    }

    /// Whether the store and the server leave it to be built at `now`.
    fn buildable(&self, now: f64) -> bool {
        let looked = match self.lookup {
            Lookup::None | Lookup::Missed => true,
            Lookup::Pending { since } => now - since >= self.spec.patience,
        };
        let served = match self.served {
            Served::No => true,
            Served::Asking { since } => now - since >= LISTING_PATIENCE,
            Served::Listed | Served::Fetching => false,
        };
        looked && served
    }
}

/// Answers had lately, the least recently used out past a cap.
#[derive(Debug, Default)]
struct Memory {
    kept: BTreeMap<String, (Rc<Vec<u8>>, u64)>,
    total: u64,
    uses: u64,
}

impl Memory {
    fn get(&mut self, key: &str) -> Option<Rc<Vec<u8>>> {
        self.uses += 1;
        let uses = self.uses;
        let (bytes, used) = self.kept.get_mut(key)?;
        *used = uses;
        Some(bytes.clone())
    }

    fn put(&mut self, key: &str, bytes: Rc<Vec<u8>>, cap: u64) {
        let size = bytes.len() as u64;
        if size > cap / 4 || self.kept.contains_key(key) {
            return;
        }
        while self.total + size > cap {
            let Some(oldest) = self.kept.iter().min_by_key(|(_, (_, used))| *used).map(|(k, _)| k.clone()) else { break };
            if let Some((gone, _)) = self.kept.remove(&oldest) {
                self.total -= gone.len() as u64;
            }
        }
        self.uses += 1;
        self.total += size;
        self.kept.insert(key.to_owned(), (bytes, self.uses));
    }
}

/// A build to be done on the page now ([`Cache::due`]): its content key, its input, and what it
/// starts from.
pub type Due = (String, Rc<Vec<u8>>, Option<Rc<Vec<u8>>>);

/// The policy of a cache of builds (see the module's docs): who asked what, where each answer is
/// being had from, and what was had. It reads no clock (times are handed in) and does nothing
/// itself: what is to be done is taken as [`Effect`]s ([`Cache::effects`]).
#[derive(Debug)]
pub struct Cache {
    entries: BTreeMap<String, Entry>,
    /// Each asker's content key, while it is asked and not taken.
    askers: BTreeMap<String, String>,
    /// Had and not taken yet, by asker.
    done: BTreeMap<String, Result<Rc<Vec<u8>>, String>>,
    memory: Memory,
    memory_cap: u64,
    listings: BTreeMap<String, Listing>,
    /// The last answer workers start from ([`Recipe::after`]), for its affinity.
    start: Option<(Affinity, Rc<Vec<u8>>)>,
    /// The content keys whose answers workers start from, and for which affinity.
    starters: BTreeMap<String, Affinity>,
    peeked: BTreeSet<Affinity>,
    /// Whether there is a store to look in.
    store: bool,
    /// The latest time handed in.
    now: f64,
    effects: Vec<Effect>,
}

impl Cache {
    /// A cache with a store to look in (`store`), memory within `memory_cap` bytes.
    pub fn new(store: bool, memory_cap: u64) -> Cache {
        Cache {
            entries: BTreeMap::new(),
            askers: BTreeMap::new(),
            done: BTreeMap::new(),
            memory: Memory::default(),
            memory_cap,
            listings: BTreeMap::new(),
            start: None,
            starters: BTreeMap::new(),
            peeked: BTreeSet::new(),
            store,
            now: 0.0,
            effects: Vec::new(),
        }
    }

    /// What is to be done now, each once.
    pub fn effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// The store is gone (it failed): lookups waiting miss.
    pub fn lose_store(&mut self) {
        self.store = false;
        let pending: Vec<String> =
            self.entries.iter().filter(|(_, e)| matches!(e.lookup, Lookup::Pending { .. })).map(|(k, _)| k.clone()).collect();
        for content in pending {
            self.missed(&content, self.now);
        }
    }

    /// Ask for `spec` under `asker` at `now`: whether it is newly asked (an asker asking the same
    /// again only changes its priority; asking another, it lets go of what it asked before).
    pub fn ask(&mut self, asker: &str, spec: Spec, now: f64) -> bool {
        self.now = self.now.max(now);
        match self.askers.get(asker) {
            Some(content) if *content == spec.content => {
                self.prioritise(asker, spec.priority);
                return false;
            }
            Some(_) => self.let_go(asker),
            None => {}
        }
        if self.done.contains_key(asker) {
            return false;
        }
        if let Some((tag, pre)) = &spec.after {
            self.starters.insert(pre.clone(), *tag);
            if self.start_of(*tag).is_none() && !self.entries.contains_key(pre) && self.store && self.peeked.insert(*tag) {
                self.effects.push(Effect::Peek(*tag, pre.clone()));
            }
        }
        if let Some(bytes) = self.memory.get(&spec.content) {
            loads::job(spec.kind, Source::Memory, 0.0);
            self.done.insert(asker.to_owned(), Ok(bytes));
            self.askers.insert(asker.to_owned(), spec.content);
            return true;
        }
        self.askers.insert(asker.to_owned(), spec.content.clone());
        if let Some(entry) = self.entries.get_mut(&spec.content) {
            let before = entry.priority();
            entry.waiters.insert(asker.to_owned(), spec.priority);
            if entry.priority() < before && entry.building == Building::Worker {
                self.effects.push(Effect::Prioritise(spec.content.clone(), entry.priority()));
            }
            return true;
        }
        let lookup = if spec.kept && self.store {
            self.effects.push(Effect::Look(spec.content.clone()));
            Lookup::Pending { since: now }
        } else {
            Lookup::None
        };
        let mut served = match &spec.group {
            Some(group) => self.served(group, &spec.content, now),
            None => Served::No,
        };
        if served == Served::Listed && lookup == Lookup::None {
            served = Served::Fetching;
            self.effects.push(Effect::Fetch(spec.content.clone()));
        }
        let content = spec.content.clone();
        let waiters = BTreeMap::from([(asker.to_owned(), spec.priority)]);
        self.entries.insert(content.clone(), Entry { spec, waiters, lookup, served, building: Building::No });
        self.advance(&content, now);
        true
    }

    /// Where an answer of `group` named `content` stands with the server at `now`: the group's
    /// list asked for if it is not known (or listed nothing a while ago).
    fn served(&mut self, group: &str, content: &str, now: f64) -> Served {
        match self.listings.get(group) {
            Some(Listing::Asking { since }) => Served::Asking { since: *since },
            Some(Listing::Has(keys)) if keys.contains(content) => Served::Listed,
            Some(Listing::Has(_)) => Served::No,
            Some(Listing::Not { at }) if now - at < UNLISTED_MS => Served::No,
            _ => {
                self.listings.insert(group.to_owned(), Listing::Asking { since: now });
                self.effects.push(Effect::List(group.to_owned()));
                Served::Asking { since: now }
            }
        }
    }

    /// Whether the server built the answer of `group` named `content`: none while its list is not
    /// known.
    pub fn on_server(&self, group: &str, content: &str) -> Option<bool> {
        match self.listings.get(group)? {
            Listing::Asking { .. } => None,
            Listing::Has(keys) => Some(keys.contains(content)),
            Listing::Not { .. } => Some(false),
        }
    }

    /// The answer workers start from for `affinity`, if it is at hand.
    pub fn start_of(&self, affinity: Affinity) -> Option<Rc<Vec<u8>>> {
        self.start.as_ref().filter(|(a, _)| *a == affinity).map(|(_, bytes)| bytes.clone())
    }

    /// Hand `content` to the workers if it may be built at `now`.
    fn advance(&mut self, content: &str, now: f64) {
        let Some(entry) = self.entries.get(content) else { return };
        if entry.building != Building::No || !entry.buildable(now) {
            return;
        }
        let affinity = entry.spec.after.as_ref().map(|(tag, _)| *tag);
        if let Some((tag, pre)) = &entry.spec.after
            && self.start_of(*tag).is_none()
            && pre != content
            && self.entries.contains_key(pre)
        {
            return;
        }
        let extra = affinity.and_then(|tag| self.start_of(tag));
        let entry = self.entries.get_mut(content).expect("found above");
        entry.building = Building::Worker;
        self.effects.push(Effect::Compute {
            content: content.to_owned(),
            input: entry.spec.input.clone(),
            priority: entry.priority(),
            affinity,
            extra,
        });
    }

    /// Patience runs out: what may be built by `now` is handed to the workers. Every frame.
    pub fn tick(&mut self, now: f64) {
        self.now = self.now.max(now);
        let waiting: Vec<String> =
            self.entries.iter().filter(|(_, e)| e.building == Building::No).map(|(k, _)| k.clone()).collect();
        for content in waiting {
            self.advance(&content, now);
        }
    }

    /// Move `asker`'s build to `priority`.
    pub fn prioritise(&mut self, asker: &str, priority: f64) {
        let Some(content) = self.askers.get(asker) else { return };
        let Some(entry) = self.entries.get_mut(content) else { return };
        let before = entry.priority();
        if let Some(p) = entry.waiters.get_mut(asker) {
            *p = priority;
        }
        if entry.priority() != before && entry.building == Building::Worker {
            self.effects.push(Effect::Prioritise(content.clone(), entry.priority()));
        }
    }

    /// Whether the store is to keep the server's answer named `content`, which was just had: the
    /// recipe of whoever waits for it keeps its answers.
    pub fn keeps(&self, content: &str) -> bool {
        self.entries.get(content).is_some_and(|entry| entry.spec.kept)
    }

    /// The answer named `content` was had from the store or the server (`from`).
    pub fn found(&mut self, content: &str, bytes: Rc<Vec<u8>>, from: Source) {
        if let Some(&tag) = self.starters.get(content)
            && self.start_of(tag).is_none()
        {
            self.start = Some((tag, bytes.clone()));
        }
        let Some(entry) = self.entries.remove(content) else { return };
        if entry.building == Building::Worker {
            self.effects.push(Effect::Cancel(content.to_owned()));
        }
        loads::job(entry.spec.kind, from, 0.0);
        self.answer(entry, Ok(bytes));
        self.release(content);
    }

    /// The store has no answer named `content` (at `now`): fetched from the server if listed
    /// there, else free to be built.
    pub fn missed(&mut self, content: &str, now: f64) {
        self.now = self.now.max(now);
        let Some(entry) = self.entries.get_mut(content) else { return };
        entry.lookup = Lookup::Missed;
        if entry.served == Served::Listed {
            entry.served = Served::Fetching;
            self.effects.push(Effect::Fetch(content.to_owned()));
        }
        self.advance(content, now);
    }

    /// Built (or failed) `from` a worker or the page in `ms`.
    pub fn built(&mut self, content: &str, built: Result<Rc<Vec<u8>>, String>, from: Source, ms: f64) {
        let Some(entry) = self.entries.remove(content) else { return };
        if let (Some(&tag), Ok(bytes)) = (self.starters.get(content), &built) {
            self.start = Some((tag, bytes.clone()));
        }
        loads::job(entry.spec.kind, from, ms);
        self.answer(entry, built);
        self.release(content);
    }

    /// `content` answered: what waited for it to start from is free to be built.
    fn release(&mut self, content: &str) {
        let Some(&tag) = self.starters.get(content) else { return };
        let waiting: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, e)| e.building == Building::No && e.spec.after.as_ref().is_some_and(|(t, _)| *t == tag))
            .map(|(k, _)| k.clone())
            .collect();
        for waiting in waiting {
            self.advance(&waiting, self.now);
        }
    }

    fn answer(&mut self, entry: Entry, answer: Result<Rc<Vec<u8>>, String>) {
        if let Ok(bytes) = &answer {
            self.memory.put(&entry.spec.content, bytes.clone(), self.memory_cap);
        }
        for asker in entry.waiters.into_keys() {
            self.done.insert(asker, answer.clone());
        }
    }

    /// No worker can build `content`: it is built on the page when taken ([`Cache::due`]).
    pub fn lost(&mut self, content: &str) {
        if let Some(entry) = self.entries.get_mut(content) {
            entry.building = Building::Page;
        }
    }

    /// The list of what the server built for `group` came (`keys`; none: nothing there) at `now`.
    pub fn listed(&mut self, group: &str, keys: Option<BTreeSet<String>>, now: f64) {
        self.now = self.now.max(now);
        let listing = keys.map_or(Listing::Not { at: now }, Listing::Has);
        let mut changed = Vec::new();
        for (content, entry) in &mut self.entries {
            if entry.spec.group.as_deref() != Some(group) || !matches!(entry.served, Served::Asking { .. }) {
                continue;
            }
            let built = matches!(&listing, Listing::Has(keys) if keys.contains(content));
            entry.served = match (built, entry.lookup) {
                (false, _) => Served::No,
                (true, Lookup::Pending { .. }) => Served::Listed,
                (true, Lookup::None | Lookup::Missed) => {
                    self.effects.push(Effect::Fetch(content.clone()));
                    Served::Fetching
                }
            };
            changed.push(content.clone());
        }
        self.listings.insert(group.to_owned(), listing);
        for content in changed {
            self.advance(&content, now);
        }
    }

    /// The server could not hand over `content` after all: it is built.
    pub fn unserved(&mut self, content: &str, now: f64) {
        self.now = self.now.max(now);
        if let Some(entry) = self.entries.get_mut(content) {
            entry.served = Served::No;
        }
        self.advance(content, now);
    }

    /// The build `asker` waits for, to be built on the page now: its content key, input and what
    /// it starts from, if no worker can build it and the store and server leave it to be built.
    pub fn due(&mut self, asker: &str, now: f64) -> Option<Due> {
        let content = self.askers.get(asker)?;
        let entry = self.entries.get(content)?;
        if entry.building != Building::Page || !entry.buildable(now) {
            return None;
        }
        let extra = entry.spec.after.as_ref().and_then(|(tag, _)| self.start_of(*tag));
        Some((content.clone(), entry.spec.input.clone(), extra))
    }

    /// Whether `asker`'s answer is had.
    pub fn ready(&self, asker: &str) -> bool {
        self.done.contains_key(asker)
    }

    /// `asker`'s answer, once had (handed over once).
    pub fn take(&mut self, asker: &str) -> Option<Result<Vec<u8>, String>> {
        let done = self.done.remove(asker)?;
        self.askers.remove(asker);
        Some(done.map(|bytes| bytes.as_ref().clone()))
    }

    /// Whether `asker` asked and has not taken.
    pub fn asked(&self, asker: &str) -> bool {
        self.askers.contains_key(asker)
    }

    /// The content key `asker` waits for.
    pub fn content_of(&self, asker: &str) -> Option<&str> {
        self.askers.get(asker).map(String::as_str)
    }

    /// Whether the answer named `content` is to be kept in the store.
    pub fn kept(&self, content: &str) -> bool {
        self.entries.get(content).is_some_and(|e| e.spec.kept)
    }

    /// Whether anyone waits for `content`.
    pub fn wanted(&self, content: &str) -> bool {
        self.entries.contains_key(content)
    }

    /// `asker` no longer waits: a build nobody waits for is let go.
    fn let_go(&mut self, asker: &str) {
        self.done.remove(asker);
        let Some(content) = self.askers.remove(asker) else { return };
        let Some(entry) = self.entries.get_mut(&content) else { return };
        entry.waiters.remove(asker);
        if entry.waiters.is_empty() {
            let entry = self.entries.remove(&content).expect("found above");
            if entry.building == Building::Worker {
                self.effects.push(Effect::Cancel(content));
            }
        }
    }

    /// Forget everything asked under keys starting with `prefix`: what waits is let go (not built
    /// if nobody else waits for it), what was had is dropped.
    pub fn forget(&mut self, prefix: &str) {
        let gone: Vec<String> = self.askers.keys().filter(|k| k.starts_with(prefix)).cloned().collect();
        for asker in gone {
            self.let_go(&asker);
        }
        self.done.retain(|k, _| !k.starts_with(prefix));
    }
}

/// How an order is built here (the page, or a headless client), handed what it starts from if any.
pub type Build = fn(&[u8], Option<&[u8]>) -> Result<Vec<u8>, String>;

/// How a [`Builds`] is set up.
#[derive(Clone, Copy)]
pub struct Config {
    /// What it builds, in what it says, and the name of its store.
    pub name: &'static str,
    /// The journal's tap its answers are taken through ([`Builds::take`]).
    pub tap: &'static str,
    /// The kind of work its workers are asked for (`pool::register`ed by the client).
    pub work: &'static str,
    /// Build an order here (the page, or a headless client), handed what it starts from if any.
    pub build: Build,
    /// How many workers it builds on.
    pub bounds: Bounds,
    /// How long a worker is kept with nothing to do, ms.
    pub idle_ms: f64,
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::Builds;
#[cfg(target_arch = "wasm32")]
pub use web::Builds;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use super::{Config, Recipe, content_key};
    use crate::loads::{self, Source};

    /// Builds on a headless client: built when taken, the server stood in for by what it was
    /// served ([`Builds::serve`]).
    pub struct Builds {
        config: Config,
        /// Asked and not taken: each's kind and order.
        asked: RefCell<BTreeMap<String, (&'static str, Vec<u8>)>>,
        /// Answers handed over as the server's, by their content key of no build.
        served: RefCell<BTreeMap<String, Vec<u8>>>,
    }

    impl Builds {
        pub fn new(config: Config) -> Builds {
            Builds { config, asked: RefCell::default(), served: RefCell::default() }
        }

        /// Have `recipe` built under `key` (unless it is asked already).
        pub fn ask<R: Recipe>(&self, key: &str, recipe: &R, _priority: f64) {
            self.asked.borrow_mut().entry(key.to_owned()).or_insert_with(|| (recipe.kind(), recipe.order()));
        }

        pub fn prioritise(&self, _key: &str, _priority: f64) {}

        /// The answer asked under `key`: built here as it is taken (the tap says whether it was
        /// had there, replaying).
        pub fn take(&self, key: &str) -> Option<Result<Vec<u8>, String>> {
            let (kind, order) = self.asked.borrow().get(key).cloned()?;
            crate::journal::tap(self.config.tap, || true).then(|| {
                self.asked.borrow_mut().remove(key);
                if let Some(answer) = self.served.borrow().get(&content_key("", &order)).cloned() {
                    loads::job(kind, Source::Server, 0.0);
                    return Ok(answer);
                }
                let started = std::time::Instant::now();
                let built = (self.config.build)(&order, None);
                let ms = started.elapsed().as_secs_f64() * 1e3;
                loads::job(kind, Source::Page, ms);
                loads::page("builds", ms);
                built
            })
        }

        pub fn asked(&self, key: &str) -> bool {
            self.asked.borrow().contains_key(key)
        }

        pub fn forget(&self, prefix: &str) {
            self.asked.borrow_mut().retain(|k, _| !k.starts_with(prefix));
        }

        pub fn settle(&self) {}

        pub fn keep_warm(&self, _warm: bool) {}

        /// One out at a time: each is built when taken.
        pub fn in_flight(&self) -> usize {
            1
        }

        /// Whether the server built `recipe`'s answer: whether it was served it.
        pub fn on_server<R: Recipe>(&self, recipe: &R) -> Option<bool> {
            Some(self.served.borrow().contains_key(&content_key("", &recipe.order())))
        }

        /// For a benchmark or a test: stand in for a page whose server built `answers` ahead (each
        /// an order and its answer), taken as the server's (the load's record counts them
        /// `Source::Server`) rather than built. Replaces what it was served before.
        pub fn serve(&self, answers: impl IntoIterator<Item = (Vec<u8>, Vec<u8>)>) {
            *self.served.borrow_mut() = answers.into_iter().map(|(order, answer)| (content_key("", &order), answer)).collect();
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::rc::Rc;

    use super::{Cache, Config, Effect, MEMORY_CAP, Recipe, Spec, build_name, content_key, listing_key};
    use crate::loads::{self, Source};
    use crate::pool::{Input, Message, Outcome, Workers};
    use crate::store::Store;

    enum Kept {
        Closed,
        Opening(js_sys::Promise),
        Open(Rc<Store>),
        Off,
    }

    struct State {
        cache: Cache,
        store: Kept,
        identity: Option<Option<Rc<str>>>,
    }

    /// Builds in a browser (see the module's docs), cheap to clone.
    #[derive(Clone)]
    pub struct Builds {
        config: Config,
        state: Rc<RefCell<State>>,
        workers: Workers,
    }

    fn now() -> f64 {
        web_sys::window().and_then(|w| w.performance()).map_or(0.0, |p| p.now())
    }

    impl Builds {
        pub fn new(config: Config) -> Builds {
            let state = State { cache: Cache::new(true, MEMORY_CAP), store: Kept::Closed, identity: None };
            Builds {
                config,
                state: Rc::new(RefCell::new(state)),
                workers: Workers::new(config.name, config.bounds, config.idle_ms),
            }
        }

        /// This build's identity: its WebAssembly's content-hashed file name (`<html
        /// data-client-wasm>`) and the data's parts installed; none for a page that names no
        /// WebAssembly (nothing is kept nor fetched then), or before the data is installed.
        fn identity(&self) -> Option<Rc<str>> {
            if let Some(known) = self.state.borrow().identity.clone() {
                return known;
            }
            let parts = integra_data::get().map(|pack| pack.parts().collect::<Vec<_>>())?;
            let identity = crate::platform::page_data("client-wasm").map(|code| Rc::from(super::identity(&code, parts)));
            self.state.borrow_mut().identity = Some(identity.clone());
            identity
        }

        /// Have `recipe` built under `key` at `priority` (less sooner), unless it is asked already
        /// (then only its priority changes).
        pub fn ask<R: Recipe>(&self, key: &str, recipe: &R, priority: f64) {
            if self.state.borrow().cache.asked(key) {
                self.prioritise(key, priority);
                return;
            }
            self.open_store();
            let identity = self.identity();
            let order = recipe.order();
            let id = identity.as_deref().unwrap_or("");
            let spec = Spec {
                kind: recipe.kind(),
                content: content_key(id, &order),
                input: Rc::new(order),
                patience: recipe.patience(),
                kept: recipe.kept() && identity.is_some(),
                group: identity.as_deref().and_then(|id| recipe.group().map(|g| listing_key(id, &g))),
                after: recipe.after().map(|(tag, pre)| (tag, content_key(id, &pre))),
                priority,
            };
            self.state.borrow_mut().cache.ask(key, spec, now());
            self.act();
        }

        /// Move what `key` asked to `priority`.
        pub fn prioritise(&self, key: &str, priority: f64) {
            self.state.borrow_mut().cache.prioritise(key, priority);
            self.act();
        }

        /// The answer to what was asked under `key`, once had (handed over once); until then
        /// nothing. Where no worker can be had it is built here, now.
        pub fn take(&self, key: &str) -> Option<Result<Vec<u8>, String>> {
            if !crate::journal::tap(self.config.tap, || self.ready(key)) {
                return None;
            }
            let taken = self.state.borrow_mut().cache.take(key);
            self.act();
            taken
        }

        fn ready(&self, key: &str) -> bool {
            let due = {
                let mut state = self.state.borrow_mut();
                if state.cache.ready(key) {
                    return true;
                }
                state.cache.due(key, now())
            };
            let Some((content, input, extra)) = due else { return false };
            let started = now();
            let built = (self.config.build)(&input, extra.as_deref().map(Vec::as_slice));
            let ms = now() - started;
            loads::page("builds", ms);
            let built = built.map(Rc::new);
            if let Ok(bytes) = &built
                && self.state.borrow().cache.kept(&content)
            {
                self.keep(content.clone(), js_sys::Uint8Array::from(bytes.as_slice()));
            }
            self.state.borrow_mut().cache.built(&content, built, Source::Page, ms);
            self.state.borrow().cache.ready(key)
        }

        pub fn asked(&self, key: &str) -> bool {
            self.state.borrow().cache.asked(key)
        }

        /// Forget everything asked under keys starting with `prefix`.
        pub fn forget(&self, prefix: &str) {
            self.state.borrow_mut().cache.forget(prefix);
            self.act();
        }

        /// Every frame: patience running out, the workers kept going.
        pub fn settle(&self) {
            self.state.borrow_mut().cache.tick(now());
            self.act();
            self.workers.pump();
        }

        /// Keep a worker however long it idles (`true`: while a world is played, so the next
        /// journey builds at once), and open the store, or let it go once idle (`false`).
        pub fn keep_warm(&self, warm: bool) {
            if warm {
                self.open_store();
            }
            self.workers.keep_warm(usize::from(warm));
        }

        /// How many builds to have out at once ([`Workers::in_flight`]).
        pub fn in_flight(&self) -> usize {
            self.workers.in_flight()
        }

        /// Whether the server's builder built `recipe`'s answer: none while its group's list is
        /// not known (it is fetched with the group's first build).
        pub fn on_server<R: Recipe>(&self, recipe: &R) -> Option<bool> {
            let (Some(group), Some(identity)) = (recipe.group(), self.identity()) else { return Some(false) };
            let content = content_key(&identity, &recipe.order());
            self.state.borrow().cache.on_server(&listing_key(&identity, &group), &content)
        }

        /// Do what the cache asks.
        fn act(&self) {
            loop {
                let effects = self.state.borrow_mut().cache.effects();
                if effects.is_empty() {
                    return;
                }
                for effect in effects {
                    self.effect(effect);
                }
            }
        }

        fn effect(&self, effect: Effect) {
            match effect {
                Effect::Look(content) => {
                    let builds = self.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        let found = builds.get(&content).await;
                        {
                            let mut state = builds.state.borrow_mut();
                            match found {
                                Some(bytes) => state.cache.found(&content, Rc::new(bytes), Source::Kept),
                                None => state.cache.missed(&content, now()),
                            }
                        }
                        builds.act();
                    });
                }
                Effect::Peek(_, content) => {
                    let builds = self.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        if let Some(bytes) = builds.get(&content).await {
                            builds.state.borrow_mut().cache.found(&content, Rc::new(bytes), Source::Kept);
                        }
                        builds.act();
                    });
                }
                Effect::List(group) => {
                    let url = self.built_url(&format!("{group}.keys"));
                    let builds = self.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        let listed = match url {
                            Some(url) => crate::platform::fetch_bytes(&url).await.ok(),
                            None => None,
                        };
                        let keys: Option<BTreeSet<String>> = listed.and_then(|bytes| {
                            let text = String::from_utf8(bytes).ok()?;
                            Some(text.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect())
                        });
                        builds.state.borrow_mut().cache.listed(&group, keys, now());
                        builds.act();
                    });
                }
                Effect::Fetch(content) => {
                    let url = self.built_url(&content);
                    let builds = self.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        let fetched = match url {
                            Some(url) => crate::platform::fetch_bytes(&url).await,
                            None => Err("no build identity".to_owned()),
                        };
                        match fetched {
                            Ok(bytes) => {
                                if builds.state.borrow().cache.keeps(&content) {
                                    builds.keep(content.clone(), js_sys::Uint8Array::from(bytes.as_slice()));
                                }
                                builds.state.borrow_mut().cache.found(&content, Rc::new(bytes), Source::Server);
                            }
                            Err(why) => {
                                crate::platform::warn(&format!("integra: a build listed on the server could not be had ({why})"));
                                builds.state.borrow_mut().cache.unserved(&content, now());
                            }
                        }
                        builds.act();
                    });
                }
                Effect::Compute { content, input, priority, affinity, extra } => {
                    let message = Message { kind: self.config.work, input: Input::Bytes(input.as_ref().clone()), extra };
                    let builds = self.clone();
                    let key = content.clone();
                    self.workers.ask(&key, priority, affinity, message, move |outcome| {
                        builds.computed(&content, outcome);
                    });
                }
                Effect::Cancel(content) => self.workers.cancel(&content),
                Effect::Prioritise(content, priority) => self.workers.prioritise(&content, priority),
            }
        }

        /// What became of building `content` on a worker.
        fn computed(&self, content: &str, outcome: Outcome) {
            match outcome {
                Outcome::Done { parts, ms } => {
                    let bytes = js_sys::Uint8Array::new(&parts.get(0));
                    if self.state.borrow().cache.kept(content) {
                        self.keep(content.to_owned(), bytes.clone());
                    }
                    self.state.borrow_mut().cache.built(content, Ok(Rc::new(bytes.to_vec())), Source::Worker, ms);
                }
                Outcome::Failed(why) | Outcome::Unfetched { why, .. } => {
                    self.state.borrow_mut().cache.built(content, Err(why), Source::Worker, 0.0);
                }
                Outcome::Lost => self.state.borrow_mut().cache.lost(content),
            }
            self.act();
        }

        /// Where on the server what its builder built for this build is.
        fn built_url(&self, name: &str) -> Option<String> {
            let identity = self.identity()?;
            Some(crate::pool::absolute(&format!("built/{}/{name}", build_name(&identity))))
        }

        /// Open the store, unless it is open (or opening, or off). A page that names no
        /// WebAssembly keeps none; before the data is installed it is left for the next to ask.
        fn open_store(&self) {
            if !matches!(self.state.borrow().store, Kept::Closed) {
                return;
            }
            let Some(identity) = self.identity() else {
                if self.state.borrow().identity.is_none() {
                    return;
                }
                self.state.borrow_mut().store = Kept::Off;
                self.state.borrow_mut().cache.lose_store();
                return;
            };
            let (builds, name, build) = (self.clone(), self.config.name, identity.to_string());
            let opened = wasm_bindgen_futures::future_to_promise(async move {
                match Store::open(&format!("integra-{name}"), build).await {
                    Ok(store) => {
                        let mut state = builds.state.borrow_mut();
                        if matches!(state.store, Kept::Opening(_)) {
                            state.store = Kept::Open(Rc::new(store));
                        }
                    }
                    Err(why) => builds.fail(&why),
                }
                Ok(wasm_bindgen::JsValue::UNDEFINED)
            });
            self.state.borrow_mut().store = Kept::Opening(opened);
        }

        /// The store failed (`why`): said once, and done without from now on.
        fn fail(&self, why: &str) {
            let was = std::mem::replace(&mut self.state.borrow_mut().store, Kept::Off);
            if !matches!(was, Kept::Off) {
                crate::platform::warn(&format!("integra: {} are not kept between visits ({why})", self.config.name));
                self.state.borrow_mut().cache.lose_store();
                self.act();
            }
        }

        /// The store, once it is open (none if it cannot be).
        async fn store(&self) -> Option<Rc<Store>> {
            loop {
                let opened = match &self.state.borrow().store {
                    Kept::Open(store) => Err(Some(store.clone())),
                    Kept::Opening(opened) => Ok(opened.clone()),
                    Kept::Closed | Kept::Off => Err(None),
                };
                match opened {
                    Ok(opened) => drop(wasm_bindgen_futures::JsFuture::from(opened).await),
                    Err(store) => return store,
                }
            }
        }

        async fn get(&self, content: &str) -> Option<Vec<u8>> {
            let store = self.store().await?;
            store.get(content).await.unwrap_or_else(|why| {
                self.fail(&why);
                None
            })
        }

        /// Keep `bytes` in the store under `content`.
        fn keep(&self, content: String, bytes: js_sys::Uint8Array) {
            let builds = self.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let Some(store) = builds.store().await else { return };
                if let Err(why) = store.put(&content, &bytes).await {
                    builds.fail(&why);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(content: &str, kind: &'static str) -> Spec {
        Spec {
            kind,
            content: content.to_owned(),
            input: Rc::new(content.as_bytes().to_vec()),
            patience: 15.0,
            kept: true,
            group: None,
            after: None,
            priority: 1.0,
        }
    }

    fn computes(effects: &[Effect]) -> Vec<String> {
        effects.iter().filter_map(|e| if let Effect::Compute { content, .. } = e { Some(content.clone()) } else { None }).collect()
    }

    #[test]
    fn a_build_is_named_by_its_code_every_part_of_its_data_and_its_question() {
        let here = identity("pkg/a.0123.wasm", [("main", 1), ("meshes", 2)]);
        assert_eq!(here, identity("pkg/a.0123.wasm", [("meshes", 2), ("main", 1)]), "in any order");
        assert_ne!(here, identity("pkg/a.4567.wasm", [("main", 1), ("meshes", 2)]), "other code");
        assert_ne!(here, identity("pkg/a.0123.wasm", [("main", 3), ("meshes", 2)]), "other data");
        assert_ne!(here, identity("pkg/a.0123.wasm", [("main", 1)]), "a part fewer");
        assert_eq!(content_key(&here, b"q"), content_key(&here, b"q"));
        assert_ne!(content_key(&here, b"q"), content_key("other", b"q"));
        assert_ne!(listing_key(&here, b"q"), content_key(&here, b"q"), "a list is not an answer");
        assert_eq!(build_name(&here).len(), 16);
    }

    /// The same question asked under several keys is built once, and every asker is answered.
    #[test]
    fn the_same_question_is_built_once_for_everyone_waiting() {
        let mut cache = Cache::new(false, MEMORY_CAP);
        assert!(cache.ask("a", spec("k", "dress"), 0.0));
        assert!(cache.ask("b", spec("k", "dress"), 0.0));
        assert_eq!(computes(&cache.effects()), ["k"], "built once");
        loads::begin("test", 0.0);
        cache.built("k", Ok(Rc::new(vec![7])), Source::Worker, 5.0);
        assert_eq!(cache.take("a"), Some(Ok(vec![7])));
        assert_eq!(cache.take("b"), Some(Ok(vec![7])));
        assert!(cache.take("a").is_none(), "handed over once");
        let load = loads::end(1.0).unwrap();
        assert_eq!(load["builds"]["dress"], serde_json::json!({ "worker": [1, 5.0] }), "counted once");
    }

    /// Answered once, a question asked again is had from memory at once; the least recently
    /// used goes past the cap, and an answer too big is never kept there.
    #[test]
    fn memory_answers_at_once_within_its_cap() {
        let mut cache = Cache::new(false, 40);
        for (k, size) in [("x", 10), ("y", 10), ("z", 10), ("u", 10)] {
            cache.ask(k, spec(k, "cover"), 0.0);
            cache.built(k, Ok(Rc::new(vec![0; size])), Source::Worker, 1.0);
            cache.take(k);
        }
        cache.effects();
        loads::begin("test", 0.0);
        assert!(cache.ask("x again", spec("x", "cover"), 0.0));
        assert!(cache.ready("x again"), "had at once");
        assert!(cache.effects().is_empty(), "nothing looked up nor built");
        assert_eq!(loads::end(1.0).unwrap()["builds"]["cover"], serde_json::json!({ "memory": 1 }));
        cache.ask("w", spec("w", "cover"), 0.0);
        cache.built("w", Ok(Rc::new(vec![0; 10])), Source::Worker, 1.0);
        cache.ask("y again", spec("y", "cover"), 0.0);
        assert!(!cache.ready("y again"), "y was the least recently used: gone for w");
        cache.ask("x third", spec("x", "cover"), 0.0);
        assert!(cache.ready("x third"));
        cache.ask("big", spec("big", "scene"), 0.0);
        cache.built("big", Ok(Rc::new(vec![0; 11])), Source::Worker, 1.0);
        cache.ask("big again", spec("big", "scene"), 0.0);
        assert!(!cache.ready("big again"), "over a quarter of the cap");
    }

    /// A lookup holds a build back from the workers only for its patience; a miss frees it at
    /// once; whichever answer comes first is taken, the other cancelled or dropped.
    #[test]
    fn the_store_and_the_workers_race_with_patience() {
        let mut cache = Cache::new(true, MEMORY_CAP);
        cache.ask("a", spec("ka", "dress"), 0.0);
        cache.ask("b", spec("kb", "dress"), 0.0);
        assert_eq!(cache.effects(), [Effect::Look("ka".into()), Effect::Look("kb".into())]);
        cache.tick(14.0);
        assert!(computes(&cache.effects()).is_empty(), "within its patience");
        cache.missed("kb", 14.0);
        assert_eq!(computes(&cache.effects()), ["kb"], "a miss is built at once");
        cache.tick(15.0);
        assert_eq!(computes(&cache.effects()), ["ka"], "past its patience it is built");
        cache.found("ka", Rc::new(vec![1]), Source::Kept);
        assert_eq!(cache.effects(), [Effect::Cancel("ka".into())], "the worker's build is called off");
        cache.built("ka", Ok(Rc::new(vec![2])), Source::Worker, 1.0);
        assert_eq!(cache.take("a"), Some(Ok(vec![1])), "the first answer is the one taken");
    }

    /// What the server built is fetched once the store missed it, never built; what it did not
    /// is built; its list holds builds back only a little, and one listing nothing is asked again.
    #[test]
    fn the_server_is_asked_by_its_list() {
        let mut cache = Cache::new(true, MEMORY_CAP);
        let listed = |content: &str| Spec { group: Some("g".into()), ..spec(content, "light") };
        cache.ask("a", listed("ka"), 0.0);
        cache.ask("b", listed("kb"), 0.0);
        let effects = cache.effects();
        assert_eq!(effects.iter().filter(|e| matches!(e, Effect::List(_))).count(), 1, "the list asked for once");
        assert_eq!(cache.on_server("g", "ka"), None, "not known yet");
        cache.listed("g", Some(["ka".to_owned()].into()), 10.0);
        assert_eq!((cache.on_server("g", "ka"), cache.on_server("g", "kb")), (Some(true), Some(false)));
        assert!(cache.effects().is_empty(), "nothing fetched nor built before the store is looked in");
        cache.missed("ka", 11.0);
        cache.missed("kb", 11.0);
        assert_eq!(cache.effects(), vec![Effect::Fetch("ka".into()), computes_one("kb", &cache)]);
        cache.found("ka", Rc::new(vec![5]), Source::Server);
        assert_eq!(cache.take("a"), Some(Ok(vec![5])));

        let mut cache = Cache::new(false, MEMORY_CAP);
        cache.ask("c", listed("kc"), 0.0);
        cache.effects();
        cache.tick(LISTING_PATIENCE - 1.0);
        assert!(computes(&cache.effects()).is_empty());
        cache.tick(LISTING_PATIENCE);
        assert_eq!(computes(&cache.effects()), ["kc"], "past its patience it is built");
        cache.listed("g", None, 1.0);
        cache.ask("d", listed("kd"), 2.0);
        assert!(!cache.effects().iter().any(|e| matches!(e, Effect::List(_))), "known to have nothing");
        cache.ask("e", listed("ke"), 1.0 + UNLISTED_MS);
        assert!(cache.effects().iter().any(|e| matches!(e, Effect::List(_))), "asked again a while later");
    }

    fn computes_one(content: &str, cache: &Cache) -> Effect {
        let _ = cache;
        Effect::Compute { content: content.into(), input: Rc::new(content.as_bytes().to_vec()), priority: 1.0, affinity: None, extra: None }
    }

    /// What the server sent is kept in the store for the next visit as what a worker built is: only
    /// where its recipe says its answers are.
    #[test]
    fn an_answer_of_the_servers_is_kept_only_if_its_recipe_keeps_them() {
        for kept in [true, false] {
            let mut cache = Cache::new(true, MEMORY_CAP);
            cache.listed("g", Some(["k".to_owned()].into()), 0.0);
            cache.ask("a", Spec { kept, group: Some("g".into()), ..spec("k", "light") }, 0.0);
            cache.missed("k", 1.0);
            assert!(cache.effects().contains(&Effect::Fetch("k".into())));
            assert_eq!(cache.keeps("k"), kept);
            cache.found("k", Rc::new(vec![5]), Source::Server);
            assert_eq!(cache.take("a"), Some(Ok(vec![5])));
        }
    }

    #[test]
    fn a_build_the_server_cannot_hand_over_is_built() {
        let mut cache = Cache::new(false, MEMORY_CAP);
        cache.listed("g", Some(["kc".to_owned()].into()), 0.0);
        cache.ask("c", Spec { group: Some("g".into()), ..spec("kc", "light") }, 0.0);
        assert_eq!(cache.effects(), [Effect::Fetch("kc".into())]);
        cache.unserved("kc", 1.0);
        assert_eq!(computes(&cache.effects()), ["kc"]);
    }

    /// A build waits while what its worker starts from is being made, and is handed it.
    #[test]
    fn a_build_waits_for_what_it_starts_from_and_is_handed_it() {
        let mut cache = Cache::new(false, MEMORY_CAP);
        cache.ask("map", spec("km", "map"), 0.0);
        let on = |c: &str| Spec { after: Some((7, "km".into())), ..spec(c, "dress") };
        cache.ask("a", on("ka"), 0.0);
        cache.ask("b", Spec { after: Some((8, "other".into())), ..spec("kb", "dress") }, 0.0);
        assert_eq!(computes(&cache.effects()), ["km", "kb"], "another map's build does not wait");
        cache.built("km", Ok(Rc::new(vec![4, 2])), Source::Worker, 1.0);
        let effects = cache.effects();
        let Some(Effect::Compute { content, affinity, extra, .. }) = effects.first() else { panic!("{effects:?}") };
        assert_eq!((content.as_str(), *affinity, extra.as_deref()), ("ka", Some(7), Some(&vec![4u8, 2])));
        assert_eq!(cache.start_of(7).as_deref(), Some(&vec![4u8, 2]));
        cache.ask("c", on("kc"), 0.0);
        assert!(!cache.effects().iter().any(|e| matches!(e, Effect::Peek(..))), "at hand: not looked up");
    }

    #[test]
    fn what_workers_start_from_is_looked_up_when_not_at_hand() {
        let mut cache = Cache::new(true, MEMORY_CAP);
        cache.ask("a", Spec { kept: false, after: Some((7, "km".into())), ..spec("ka", "cover") }, 0.0);
        assert!(cache.effects().contains(&Effect::Peek(7, "km".into())));
        cache.found("km", Rc::new(vec![9]), Source::Kept);
        assert_eq!(cache.start_of(7).as_deref(), Some(&vec![9u8]));
        cache.ask("b", Spec { kept: false, after: Some((7, "km".into())), ..spec("kb", "cover") }, 0.0);
        assert!(!cache.effects().iter().any(|e| matches!(e, Effect::Peek(..))));
    }

    /// Forgotten, what waits is let go (its build called off if nobody else waits), what was had
    /// is dropped; an answer for what is no longer asked changes nothing.
    #[test]
    fn forgetting_lets_builds_go_unless_another_waits() {
        let mut cache = Cache::new(false, MEMORY_CAP);
        cache.ask("s:a", spec("k1", "cover"), 0.0);
        cache.ask("t:a", spec("k1", "cover"), 0.0);
        cache.ask("s:b", spec("k2", "cover"), 0.0);
        cache.effects();
        cache.forget("s:");
        assert_eq!(cache.effects(), [Effect::Cancel("k2".into())], "k1 is still waited for");
        assert!(!cache.asked("s:a") && cache.asked("t:a"));
        cache.built("k2", Ok(Rc::new(vec![1])), Source::Worker, 1.0);
        assert!(cache.take("s:b").is_none());
        cache.built("k1", Ok(Rc::new(vec![2])), Source::Worker, 1.0);
        assert_eq!(cache.take("t:a"), Some(Ok(vec![2])));
    }

    /// An asker asking another question lets go of the first; the first's answer is not the new.
    #[test]
    fn a_key_asked_anew_is_answered_anew() {
        let mut cache = Cache::new(false, MEMORY_CAP);
        cache.ask("a", spec("k1", "dress"), 0.0);
        cache.ask("a", spec("k2", "dress"), 0.0);
        let effects = cache.effects();
        assert!(effects.contains(&Effect::Cancel("k1".into())));
        cache.built("k1", Ok(Rc::new(vec![1])), Source::Worker, 1.0);
        assert!(!cache.ready("a"));
        cache.built("k2", Ok(Rc::new(vec![2])), Source::Worker, 1.0);
        assert_eq!(cache.take("a"), Some(Ok(vec![2])));
    }

    #[test]
    fn a_builds_priority_is_its_most_eager_waiters() {
        let mut cache = Cache::new(false, MEMORY_CAP);
        cache.ask("a", Spec { priority: 9.0, ..spec("k", "cover") }, 0.0);
        cache.effects();
        cache.ask("b", Spec { priority: 3.0, ..spec("k", "cover") }, 0.0);
        assert_eq!(cache.effects(), [Effect::Prioritise("k".into(), 3.0)]);
        cache.prioritise("a", 1.0);
        assert_eq!(cache.effects(), [Effect::Prioritise("k".into(), 1.0)]);
        cache.prioritise("b", 2.0);
        assert!(cache.effects().is_empty(), "a still leads");
    }

    /// Where no worker can build, it is built on the page when taken.
    #[test]
    fn a_build_no_worker_can_do_is_built_on_the_page() {
        let mut cache = Cache::new(false, MEMORY_CAP);
        cache.ask("a", spec("k", "prop"), 0.0);
        assert!(cache.due("a", 0.0).is_none(), "the workers have it");
        cache.lost("k");
        let (content, input, extra) = cache.due("a", 0.0).expect("the page builds it");
        assert_eq!((content.as_str(), input.as_slice(), extra), ("k", &b"k"[..], None));
        cache.built("k", Ok(Rc::new(vec![3])), Source::Page, 2.0);
        assert_eq!(cache.take("a"), Some(Ok(vec![3])));
    }

    #[test]
    fn a_failed_store_turns_lookups_into_misses() {
        let mut cache = Cache::new(true, MEMORY_CAP);
        cache.ask("a", spec("k", "dress"), 0.0);
        cache.effects();
        cache.lose_store();
        assert_eq!(computes(&cache.effects()), ["k"]);
        cache.ask("b", spec("k2", "dress"), 0.0);
        assert_eq!(computes(&cache.effects()), ["k2"], "no store: built at once");
    }

    #[test]
    fn failures_are_handed_to_every_waiter_and_never_kept_in_memory() {
        let mut cache = Cache::new(false, MEMORY_CAP);
        cache.ask("a", spec("k", "dress"), 0.0);
        cache.ask("b", spec("k", "dress"), 0.0);
        cache.built("k", Err("no".into()), Source::Worker, 1.0);
        assert_eq!(cache.take("a"), Some(Err("no".into())));
        assert_eq!(cache.take("b"), Some(Err("no".into())));
        cache.ask("c", spec("k", "dress"), 0.0);
        assert!(!cache.ready("c"), "asked again, built again");
    }
}
