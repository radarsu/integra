//! A build's definitions of one kind, one file each, read one at a time ([`Catalog`]).

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use integra_kernel::DefId;

use crate::{Need, Pack, request};

/// A build's definitions of one kind (a game's skills, prop kinds, monster kinds): one file each,
/// `<dir>/<key>.json` of a [`Pack`], named by the [`DefId`] of its key, each read and parsed the
/// first time something asks for it and never all at once. Knowing which there are reads nothing:
/// the pack's index lists them. What a world is given its definitions from
/// (`integra_kernel::def::Library`), and what checks one piece of build data against another.
///
/// In a browser the files are the [`LAZY`](crate::LAZY) part's: one not fetched yet is not
/// there, and a game's rules there read a world's definitions from the world, never from here. So
/// what reads a definition's file is split by where it may run, and the compiler holds each to it:
///
/// - **the index** ([`Catalog::id`], [`Catalog::key`], [`Catalog::keys`]): which definitions there
///   are, none of it read. Everywhere; what a parser checks a name against.
/// - **[`Catalog::want`]**: a definition if it has arrived ([`Wanted`]), else fetched. Everywhere;
///   its caller says what it does while one is still coming.
/// - **[`Catalog::get`], [`Catalog::by_key`], [`Catalog::source`], [`Catalog::every`]**: a
///   definition read now. Natively only (a server, tools, tests): a browser build that calls one
///   does not compile, since there `None` would mean "not arrived yet", not "no such definition".
pub struct Catalog<D: 'static> {
    pack: fn() -> &'static Pack,
    dir: &'static str,
    parse: fn(&str, &str) -> Result<D, String>,
    ready: Option<fn(&str, Need) -> bool>,
    index: OnceLock<BTreeMap<DefId, &'static str>>,
    parsed: Mutex<BTreeMap<DefId, &'static D>>,
}

impl<D: Send + Sync + 'static> Catalog<D> {
    /// The definitions under `dir` (relative to the data directory) of the pack `pack` answers
    /// (the process's: [`crate::get_or_load`] with the game's own directory), each made from its
    /// key and its file's text by `parse`.
    pub const fn new(
        pack: fn() -> &'static Pack,
        dir: &'static str,
        parse: fn(&str, &str) -> Result<D, String>,
    ) -> Catalog<D> {
        Catalog { pack, dir, parse, ready: None, index: OnceLock::new(), parsed: Mutex::new(BTreeMap::new()) }
    }

    /// [`Catalog::new`], of definitions whose parse reads another's (a scroll its skill's): `ready`
    /// says from a file's text whether what its parse reads is here, asking for it as soon as the
    /// `Need` given says if not. Until it is, [`Catalog::want`] finds the definition still coming.
    pub const fn waiting(
        pack: fn() -> &'static Pack,
        dir: &'static str,
        parse: fn(&str, &str) -> Result<D, String>,
        ready: fn(&str, Need) -> bool,
    ) -> Catalog<D> {
        let mut catalog = Catalog::new(pack, dir, parse);
        catalog.ready = Some(ready);
        catalog
    }

    /// Every key, by id, none of it read. Panics if two keys share an id, naming both.
    fn index(&self) -> &BTreeMap<DefId, &'static str> {
        self.index.get_or_init(|| {
            let mut index = BTreeMap::new();
            let paths = (self.pack)().paths(self.dir).filter(|p| !p.contains('/'));
            for key in paths.filter_map(|p| p.strip_suffix(".json")) {
                if let Some(other) = index.insert(DefId::of(key), key) {
                    panic!("{0}/{key}.json and {0}/{other}.json share an id: rename one", self.dir);
                }
            }
            index
        })
    }

    /// The folder its files are in, relative to the data directory.
    pub fn dir(&self) -> &'static str {
        self.dir
    }

    /// The key of definition `id`, if the build has it.
    pub fn key(&self, id: DefId) -> Option<&'static str> {
        self.index().get(&id).copied()
    }

    /// The id of the definition keyed `key`, if the build has it.
    pub fn id(&self, key: &str) -> Option<DefId> {
        let id = DefId::of(key);
        (self.key(id) == Some(key) || integra_kernel::fault!("data.unknown_key_gets_id")).then_some(id)
    }

    /// Every definition's id and key, in id order, none of it read.
    pub fn keys(&self) -> impl Iterator<Item = (DefId, &'static str)> + '_ {
        self.index().iter().map(|(&id, &key)| (id, key))
    }

    fn path(&self, key: &str) -> String {
        format!("{}/{key}.json", self.dir)
    }

    fn text(&self, path: &str) -> Option<&'static str> {
        (self.pack)().file(path).and_then(|file| file.text)
    }

    /// The text of definition `id`'s file, if the build has it. Natively only ([`Catalog`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn source(&self, id: DefId) -> Option<&'static str> {
        self.text(&self.path(self.key(id)?))
    }

    /// Definition `id`, its file read and parsed the first time it is asked for, if the build has
    /// it. Panics if its file does not parse, naming it. Natively only ([`Catalog`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn get(&self, id: DefId) -> Option<&'static D> {
        self.read(id)
    }

    /// Definition `id` if its file is here (in a browser, once it has arrived).
    fn read(&self, id: DefId) -> Option<&'static D> {
        if let Some(&parsed) = self.parsed.lock().expect("not poisoned").get(&id) {
            return Some(parsed);
        }
        let key = self.key(id)?;
        let text = self.text(&self.path(key))?;
        let parsed = (self.parse)(key, text).unwrap_or_else(|why| panic!("{}/{key}.json is invalid: {why}", self.dir));
        let parsed: &'static D = Box::leak(Box::new(parsed));
        Some(*self.parsed.lock().expect("not poisoned").entry(id).or_insert(parsed))
    }

    /// Definition `id` if it is here; else, in a browser, its file is fetched as soon as `need`
    /// says ([`request`]) and it is here once it has arrived: what code that runs in a browser
    /// reads the build's definitions by (a client making a level's creatures ready before it is
    /// entered, a name shown). Natively it is always here.
    pub fn want(&self, id: DefId, need: Need) -> Wanted<D> {
        match self.want_source(id, need) {
            Wanted::Here(text) if self.ready.is_some_and(|ready| !ready(text, need)) => Wanted::Coming,
            Wanted::Here(_) => Wanted::Here(self.read(id).expect("its file is here")),
            Wanted::Coming => Wanted::Coming,
            Wanted::Unknown => Wanted::Unknown,
        }
    }

    /// The text of definition `id`'s file as [`Catalog::want`] finds it.
    pub fn want_source(&self, id: DefId, need: Need) -> Wanted<str> {
        let Some(key) = self.key(id) else { return Wanted::Unknown };
        let path = self.path(key);
        match self.text(&path) {
            Some(text) => Wanted::Here(text),
            None => {
                request(&path, need);
                Wanted::Coming
            }
        }
    }

    /// The definition keyed `key`. Natively only ([`Catalog`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn by_key(&self, key: &str) -> Option<&'static D> {
        self.get(self.id(key)?)
    }

    /// Every definition, in id order: every file read and parsed. For tools, tests and checks of
    /// the whole data, never for play.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn every(&self) -> Vec<(DefId, &'static D)> {
        self.index().keys().filter_map(|&id| Some((id, self.get(id)?))).collect()
    }
}

/// What [`Catalog::want`] finds of a definition.
#[must_use = "a definition may still be coming: say what happens until it is here"]
#[derive(Debug)]
pub enum Wanted<D: ?Sized + 'static> {
    /// It is here.
    Here(&'static D),
    /// The build has it, but its file has not arrived yet: it is asked for.
    Coming,
    /// The build has no such definition.
    Unknown,
}

impl<D: ?Sized> Wanted<D> {
    /// The definition if it is here: what a caller that does without it until then (a name it
    /// shows another way, a model drawn once it lands) reads.
    pub fn here(self) -> Option<&'static D> {
        match self {
            Wanted::Here(found) => Some(found),
            Wanted::Coming | Wanted::Unknown => None,
        }
    }
}
