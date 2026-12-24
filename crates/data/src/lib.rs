//! # integra-data
//!
//! A game's data files, read when the program runs rather than compiled into it, so editing data
//! recompiles nothing.
//!
//! **What is read.** The data directory's `pack.json` ([`SPEC`], a [`Spec`]) names the files a
//! game reads, in named parts: each part a list of directories (relative to the data directory,
//! `""` for all of it) and the extensions taken from them, every file under them. A file no part
//! names is not in the [`Pack`], natively either, so what a native test reads a browser has too.
//!
//! **Where it comes from.** Natively from the data directory ([`Pack::read`]: a server's `--data`
//! with [`load`], or a tool's and a test's default with [`get_or_load`]): an index of every file
//! the spec names (its part and its [`Stamp`]: size and content hash), each file read from disk
//! the first time something reads it and kept from then on, so a process holds what it read and
//! nothing else. In a browser from the parts it fetched from the server that read them
//! ([`Pack::encode`], [`install`]), so a client plays by the very files its server does. Each part
//! has a [`Pack::fingerprint`]: the hash of its index; a client and its server compare that of
//! [`MAIN`], the part every client installs.
//!
//! **The lazy part.** Part [`LAZY`] is never packed whole: [`MAIN`]'s blob lists each of its files
//! by stamp (so main's fingerprint covers them too), and a browser fetches one when something asks
//! for it ([`request`], as soon as it is [`Need`]ed), from where the server sends it ([`url`]: named
//! by its hash, so a browser keeps it for good). How soon decides what is had:
//!
//! - **`Now` and `Soon`**: fetched ahead of the page's other requests and held from then on
//!   ([`arrive`]). Until it has arrived a browser's readers find no such file: whatever reads one
//!   does without it, and has it once it lands. One that cannot be had is fetched again by the
//!   loader itself, waiting longer after each failure ([`refused`]).
//! - **`Later`**: only warmed. The loader is handed such files one at a time, and only while
//!   nothing asked for sooner is on its way ([`requests`]); it fetches each into the browser's cache
//!   at low priority (none at all on a connection that saves data) and drops its bytes
//!   ([`warmed`]). A warmed file is not readable, and asking for it `Later` again fetches nothing;
//!   asked for sooner, it is fetched again (from the browser's cache, in milliseconds) and held. A
//!   warm that fails is forgotten, not tried again.
//!
//! A file is asked for once, when the need appears, and a reader waiting on one looks again when
//! the count of [`arrivals`] moves, not every frame.
//!
//! **Taken once.** A heavy file its reader copies elsewhere (to the GPU) need not be held: asked
//! for with [`request_once`], its bytes arrive into a store of their own, are handed to the first
//! [`take`] and dropped from the store. They never become `'static` and no other reader sees them
//! ([`get`]'s [`Pack::file`] does not); asked for once more after it was taken, the file is fetched
//! again (from the browser's cache). Natively [`take`] reads the file from the data directory there
//! and then and keeps nothing ([`Pack::take`]).
//!
//! **Definitions, one file each.** A [`Catalog`] is a build's definitions of one kind (`<dir>/<key>.json`,
//! named by the `DefId` of its key): its index read from the pack's, none of its files, and each
//! file read and parsed the first time it is asked for ([`Catalog::want`] everywhere, fetching it in
//! a browser; [`Catalog::get`] natively only).
//!
//! **One per process.** [`install`], [`load`] or [`get_or_load`] sets it once, before anything
//! reads it; the files held live as long as the program (every accessor hands out `'static` data,
//! but [`take`], which hands its bytes over).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::Deserialize;

mod catalog;

pub use catalog::{Catalog, Wanted};

/// The file in the data directory that says what is read: a [`Spec`].
pub const SPEC: &str = "pack.json";

/// The part every spec has and every client installs, whose fingerprint a client and its server
/// compare ([`fingerprint`]).
pub const MAIN: &str = "main";

/// The part whose files a browser fetches one at a time as they are asked for ([`request`]),
/// never as a blob: [`MAIN`]'s blob lists them.
pub const LAZY: &str = "lazy";

/// Where the server sends the lazy part's files, relative to the page: each at
/// `<URL_DIR>/<path without its extension>.<16 hex digits of its hash>.<extension>` ([`url`]).
pub const URL_DIR: &str = "data/files";

/// What a packed part starts with, and the version of its layout.
const MAGIC: &[u8; 8] = b"INTGDATA";
const VERSION: u32 = 2;

/// What of a data directory a game reads: its parts, by name, each a list of rules.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    parts: BTreeMap<String, Vec<Rule>>,
}

/// Every file under `dir` (relative to the data directory, `""` for all of it) with one of
/// `extensions` (lower case, without the dot), only those `only` names if it names any, and but
/// those `except` names (both paths relative to `dir`; one ending in `/` names a directory, every
/// file under it).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    dir: String,
    extensions: Vec<String>,
    #[serde(default)]
    only: Vec<String>,
    #[serde(default)]
    except: Vec<String>,
}

impl Rule {
    /// Whether it takes `path` (relative to the data directory), its extension `extension`.
    fn takes(&self, path: &str, extension: &str) -> bool {
        let names = |names: &[String], relative: &str| {
            names.iter().any(|n| n == relative || (n.ends_with('/') && relative.starts_with(n.as_str())))
        };
        self.extensions.iter().any(|e| e == extension)
            && under(&self.dir, path).is_some_and(|relative| {
                (self.only.is_empty() || names(&self.only, relative)) && !names(&self.except, relative)
            })
    }
}

impl Spec {
    pub fn parse(text: &str) -> Result<Spec, String> {
        let spec: Spec = serde_json::from_str(text).map_err(|e| format!("{SPEC}: {e}"))?;
        if !spec.parts.contains_key(MAIN) {
            return Err(format!("{SPEC} has no part `{MAIN}`"));
        }
        Ok(spec)
    }

    /// The part `path` (relative to the data directory, `/` between names) belongs to: the first,
    /// by name, of those with a rule taking it (so [`LAZY`] before [`MAIN`]). The spec itself
    /// belongs to none.
    pub fn part_of(&self, path: &str) -> Option<&str> {
        if path == SPEC {
            return None;
        }
        let extension = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())?;
        self.parts
            .iter()
            .find(|(_, rules)| rules.iter().any(|rule| rule.takes(path, &extension)))
            .map(|(name, _)| name.as_str())
    }

    pub fn parts(&self) -> impl Iterator<Item = &str> {
        self.parts.keys().map(String::as_str)
    }
}

/// How soon something is needed: what a file is [`request`]ed with, and what a client ranks
/// everything it loads by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Need {
    /// On screen now (or waited for): fetched and prepared before anything else.
    Now,
    /// Likely on screen next: fetched and prepared in the background, after what is needed now.
    Soon,
    /// Possibly needed later in this visit: only fetched into the browser's cache, one at a time
    /// and only while nothing more urgent is on the way (never on a connection that asks to save
    /// data), its bytes dropped once there ([`warmed`]): not readable, nor prepared, until it is
    /// asked for sooner, when it is fetched again from that cache.
    Later,
}

/// A file's size (bytes) and the hash of its content: what tells one version from another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    pub hash: u64,
}

impl Stamp {
    pub fn of(bytes: &[u8]) -> Stamp {
        Stamp { size: bytes.len() as u64, hash: hash(bytes) }
    }
}

/// One file: its bytes, and its text when they are UTF-8.
#[derive(Clone, Copy, Debug)]
pub struct File {
    pub bytes: &'static [u8],
    pub text: Option<&'static str>,
}

impl File {
    fn new(bytes: &'static [u8]) -> File {
        File { bytes, text: std::str::from_utf8(bytes).ok() }
    }
}

/// One file of the index: its part, its stamp, and its bytes once they are held.
#[derive(Debug)]
struct Entry {
    part: &'static str,
    stamp: Stamp,
    held: OnceLock<File>,
}

/// A game's data: every file its spec names, by path relative to the data directory (`/` between
/// names), in path order, with its part and its stamp, and its bytes once they are held: natively
/// read from the data directory when first read, in a browser installed with their part or
/// [`arrive`]d one at a time (the lazy part).
#[derive(Debug, Default)]
pub struct Pack {
    files: BTreeMap<&'static str, Entry>,
    fingerprints: BTreeMap<&'static str, u64>,
    /// The data directory files not held yet are read from: none for the parts a browser
    /// installed.
    root: Option<std::path::PathBuf>,
}

impl Pack {
    /// The index of every file `root`'s spec names (all its parts): each file read once to stamp
    /// it (on every core), none kept.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read(root: &std::path::Path) -> Result<Pack, String> {
        let spec_path = root.join(SPEC);
        let text = std::fs::read_to_string(&spec_path).map_err(|e| format!("{}: {e}", spec_path.display()))?;
        let spec = Spec::parse(&text)?;
        let parts: Vec<&'static str> = spec.parts().map(|part| leak_str(part.to_owned())).collect();
        let mut found = Vec::new();
        walk(root, root, &mut found)?;
        let named: Vec<(String, std::path::PathBuf, &'static str)> = found
            .into_iter()
            .filter_map(|(relative, absolute)| {
                let part = spec.part_of(&relative)?;
                let part = *parts.iter().find(|p| **p == part).expect("a part of the spec");
                Some((relative, absolute, part))
            })
            .collect();
        let stamps = stamp_all(&named)?;
        let mut pack = Pack { root: Some(root.to_path_buf()), ..Pack::default() };
        for ((relative, _, part), stamp) in named.into_iter().zip(stamps) {
            pack.files.insert(leak_str(relative), Entry { part, stamp, held: OnceLock::new() });
        }
        for &part in parts.iter().filter(|p| **p != LAZY) {
            let fingerprint = hash(&pack.index(part));
            pack.fingerprints.insert(part, fingerprint);
        }
        Ok(pack)
    }

    /// Part `part` as one blob, to hand a browser ([`Pack::decode`], [`install`]): its files, and
    /// for [`MAIN`] the stamp of every file of [`LAZY`]. Files not held are read for it, not kept.
    pub fn encode(&self, part: &str) -> Result<Vec<u8>, String> {
        let fingerprint = self.fingerprint(part).ok_or_else(|| format!("data pack: no part `{part}` to encode"))?;
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&fingerprint.to_le_bytes());
        put(&mut out, part.as_bytes());
        let files: Vec<_> = self.of(part).collect();
        out.extend_from_slice(&(files.len() as u32).to_le_bytes());
        for (path, entry) in files {
            put(&mut out, path.as_bytes());
            match entry.held.get() {
                Some(file) => put(&mut out, file.bytes),
                None => put(&mut out, &self.load(path)?),
            }
        }
        if part == MAIN {
            self.stamps(LAZY, &mut out);
        }
        Ok(out)
    }

    /// Part `part`'s index: each of its files' path and stamp, in path order, then for [`MAIN`]
    /// every lazy file's. Its hash is the part's fingerprint.
    fn index(&self, part: &str) -> Vec<u8> {
        let mut index = Vec::new();
        self.stamps(part, &mut index);
        if part == MAIN && !integra_kernel::fault!("data.main_fingerprint_skips_lazy") {
            self.stamps(LAZY, &mut index);
        }
        index
    }

    /// The paths and stamps of part `part`'s files, counted.
    fn stamps(&self, part: &str, out: &mut Vec<u8>) {
        let files: Vec<_> = self.of(part).collect();
        out.extend_from_slice(&(files.len() as u32).to_le_bytes());
        for (path, entry) in files {
            put(out, path.as_bytes());
            out.extend_from_slice(&entry.stamp.size.to_le_bytes());
            out.extend_from_slice(&entry.stamp.hash.to_le_bytes());
        }
    }

    fn of<'a>(&'a self, part: &'a str) -> impl Iterator<Item = (&'static str, &'a Entry)> + 'a {
        self.files.iter().filter(move |(_, entry)| entry.part == part).map(|(&path, entry)| (path, entry))
    }

    /// A part [`Pack::encode`] wrote, read back; refused if it is not one or is damaged.
    pub fn decode(blob: Vec<u8>) -> Result<Pack, String> {
        let blob: &'static [u8] = leak(blob);
        let bad = |why: &str| format!("data pack: {why}");
        if blob.len() < 20 || &blob[..8] != MAGIC {
            return Err(bad("not a data pack"));
        }
        if u32::from_le_bytes(blob[8..12].try_into().unwrap()) != VERSION {
            return Err(bad("another version (reload the page)"));
        }
        let fingerprint = u64::from_le_bytes(blob[12..20].try_into().unwrap());
        let mut r = Cursor { blob, at: 20 };
        let part = std::str::from_utf8(r.blob()?).map_err(|_| bad("a part name that is not UTF-8"))?;
        let mut pack = Pack::default();
        for _ in 0..r.count()? {
            let path = std::str::from_utf8(r.blob()?).map_err(|_| bad("a path that is not UTF-8"))?;
            let bytes = r.blob()?;
            let held = OnceLock::new();
            held.set(File::new(bytes)).expect("a new cell");
            pack.files.insert(path, Entry { part, stamp: Stamp::of(bytes), held });
        }
        if part == MAIN {
            for _ in 0..r.count()? {
                let path = std::str::from_utf8(r.blob()?).map_err(|_| bad("a path that is not UTF-8"))?;
                let stamp = Stamp { size: r.u64()?, hash: r.u64()? };
                pack.files.insert(path, Entry { part: LAZY, stamp, held: OnceLock::new() });
            }
        }
        if r.at != blob.len() || hash(&pack.index(part)) != fingerprint {
            return Err(bad("damaged"));
        }
        pack.fingerprints.insert(part, fingerprint);
        Ok(pack)
    }

    /// `other`'s files and parts added to these (another part of the same data).
    pub fn merge(&mut self, other: Pack) -> Result<(), String> {
        for part in other.fingerprints.keys() {
            if self.fingerprints.contains_key(part) {
                return Err(format!("data pack: part `{part}` twice"));
            }
        }
        if let Some(path) = other.files.keys().find(|path| self.files.contains_key(*path)) {
            return Err(format!("data pack: `{path}` in two parts"));
        }
        self.files.extend(other.files);
        self.fingerprints.extend(other.fingerprints);
        Ok(())
    }

    /// The parts this holds as blobs (every part but [`LAZY`]), each with its fingerprint (of its
    /// index).
    pub fn parts(&self) -> impl Iterator<Item = (&'static str, u64)> + '_ {
        self.fingerprints.iter().map(|(&part, &f)| (part, f))
    }

    /// Part `part`'s fingerprint, if this holds it.
    pub fn fingerprint(&self, part: &str) -> Option<u64> {
        self.fingerprints.get(part).copied()
    }

    /// File `path`, if the data has it: natively read now if it was not before (and kept); in a
    /// browser, a lazy file only once it has arrived ([`request`]).
    pub fn file(&self, path: &str) -> Option<File> {
        let (&path, entry) = self.files.get_key_value(path)?;
        self.held(path, entry)
    }

    fn held(&self, path: &str, entry: &Entry) -> Option<File> {
        if let Some(file) = entry.held.get() {
            return Some(*file);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.root.is_some() {
            let file = entry.held.get_or_init(|| {
                File::new(leak(self.load(path).unwrap_or_else(|e| panic!("the game's data: {e}"))))
            });
            return Some(*file);
        }
        let _ = path;
        None
    }

    /// File `path` read from the data directory now and checked against its stamp, not kept: what
    /// a server sends of a file nothing in it reads.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(&self, path: &str) -> Result<Vec<u8>, String> {
        let entry = self.files.get(path).ok_or_else(|| format!("{path}: not in the data"))?;
        let root = self.root.as_ref().ok_or_else(|| format!("{path}: no data directory to read it from"))?;
        let absolute = root.join(path);
        let bytes = std::fs::read(&absolute).map_err(|e| format!("{}: {e}", absolute.display()))?;
        if Stamp::of(&bytes) != entry.stamp && !integra_kernel::fault!("data.load_accepts_changed_file") {
            return Err(format!("{}: changed since the data was read (restart on the new data)", absolute.display()));
        }
        Ok(bytes)
    }

    /// In a browser no file is read from disk.
    #[cfg(target_arch = "wasm32")]
    pub fn load(&self, path: &str) -> Result<Vec<u8>, String> {
        Err(format!("{path}: a browser reads no data directory"))
    }

    /// Every file under `dir` (`""` for all) the data holds or reads now (see [`Pack::file`]), by
    /// path relative to it, in path order.
    pub fn dir<'a>(&'a self, dir: &'a str) -> impl Iterator<Item = (&'static str, File)> + 'a {
        self.files.iter().filter_map(move |(&path, entry)| {
            let relative = under(dir, path)?;
            Some((relative, self.held(path, entry)?))
        })
    }

    /// Every file under `dir` (`""` for all), held or not, by path relative to it, in path order:
    /// what there is, none of it read.
    pub fn paths<'a>(&'a self, dir: &'a str) -> impl Iterator<Item = &'static str> + 'a {
        self.files.keys().filter_map(move |&path| under(dir, path))
    }

    /// Every file, in path order: (path, its stamp, its part).
    pub fn entries(&self) -> impl Iterator<Item = (&'static str, Stamp, &'static str)> + '_ {
        self.files.iter().map(|(&path, entry)| (path, entry.stamp, entry.part))
    }

    /// File `path`'s part and stamp, if the data has it.
    pub fn stamp(&self, path: &str) -> Option<(&'static str, Stamp)> {
        self.files.get(path).map(|entry| (entry.part, entry.stamp))
    }

    /// How many files part `part` holds and their bytes.
    pub fn weight(&self, part: &str) -> (usize, u64) {
        self.of(part).fold((0, 0), |(n, bytes), (_, entry)| (n + 1, bytes + entry.stamp.size))
    }

    /// How many files are held in memory now and their bytes.
    pub fn held_now(&self) -> (usize, u64) {
        self.files
            .values()
            .filter(|entry| entry.held.get().is_some())
            .fold((0, 0), |(n, bytes), entry| (n + 1, bytes + entry.stamp.size))
    }

    /// Every file held now, by path, in path order: natively, those read since the index was
    /// made (what a test of what a process reads looks at).
    pub fn held_paths(&self) -> Vec<&'static str> {
        self.files.iter().filter(|(_, entry)| entry.held.get().is_some()).map(|(path, _)| *path).collect()
    }

    /// The data directory it reads files from, natively.
    pub fn root(&self) -> Option<&std::path::Path> {
        self.root.as_deref()
    }

    /// Where lazy file `path` is served, relative to the page ([`URL_DIR`]), if it is one.
    pub fn url(&self, path: &str) -> Option<String> {
        let entry = self.files.get(path).filter(|entry| entry.part == LAZY)?;
        let (stem, extension) = path.rsplit_once('.')?;
        Some(format!("{URL_DIR}/{stem}.{:016x}.{extension}", entry.stamp.hash))
    }

    /// Lazy file `served` (named as [`Pack::url`] names it, after [`URL_DIR`]`/`): its path, if it
    /// is that version of one.
    pub fn served(&self, served: &str) -> Option<&'static str> {
        let (rest, extension) = served.rsplit_once('.')?;
        let (stem, hash) = rest.rsplit_once('.')?;
        let hash = u64::from_str_radix(hash, 16).ok().filter(|_| hash.len() == 16)?;
        let (&path, entry) = self.files.get_key_value(format!("{stem}.{extension}").as_str())?;
        (entry.part == LAZY && entry.stamp.hash == hash).then_some(path)
    }

    /// Lazy file `path`, fetched: held from now on. Refused if it is no file of the lazy part, or
    /// not the version the data names (the server's data changed since this was installed).
    pub fn arrive(&self, path: &str, bytes: Vec<u8>) -> Result<(), String> {
        let (_, entry) = self.fetched(path, &bytes)?;
        if entry.held.get().is_none() {
            let _ = entry.held.set(File::new(leak(bytes)));
        }
        Ok(())
    }

    /// Lazy file `path` (as the data names it) and its entry, `bytes` fetched for it: refused if it
    /// is no file of the lazy part, or `bytes` are not the version the data names.
    fn fetched(&self, path: &str, bytes: &[u8]) -> Result<(&'static str, &Entry), String> {
        let (&path, entry) = self
            .files
            .get_key_value(path)
            .filter(|(_, entry)| entry.part == LAZY)
            .ok_or_else(|| format!("{path}: no lazy file"))?;
        if Stamp::of(bytes) != entry.stamp && !integra_kernel::fault!("data.arrival_accepts_other_version") {
            return Err(format!("{path}: another version than the data names (reload the page)"));
        }
        Ok((path, entry))
    }

    /// File `path`'s bytes, handed over and not kept: natively read from the data directory now
    /// (checked against its stamp, as [`Pack::load`] does); a file held already (read before,
    /// installed with its part, or arrived) copied. In a browser nothing for a lazy file not held
    /// (see [`take`] for one asked for once).
    pub fn take(&self, path: &str) -> Option<Vec<u8>> {
        let entry = self.files.get(path)?;
        if let Some(file) = entry.held.get() {
            return Some(file.bytes.to_vec());
        }
        self.root.is_some().then(|| self.load(path).unwrap_or_else(|e| panic!("the game's data: {e}")))
    }
}

/// `path` relative to `dir` (`""` for all), if it is under it.
fn under<'p>(dir: &str, path: &'p str) -> Option<&'p str> {
    if dir.is_empty() { Some(path) } else { path.strip_prefix(dir)?.strip_prefix('/') }
}

static PACK: OnceLock<Pack> = OnceLock::new();
/// The directory [`PACK`] was read from, when it was read natively.
#[cfg(not(target_arch = "wasm32"))]
static ROOT: OnceLock<std::path::PathBuf> = OnceLock::new();
/// Held while the data is set, so a pack and the directory it came from are set together.
static SETTING: Mutex<()> = Mutex::new(());

/// How long a lazy file that could not be had waits before the loader fetches it again,
/// milliseconds of its clock ([`refused`]): twice as long after each failure in a row, up to
/// [`RETRY_MAX_MS`].
pub const RETRY_MS: f64 = 500.0;
pub const RETRY_MAX_MS: f64 = 30_000.0;

/// What the loader is asked for and has: the lazy files asked for ([`request`], [`request_once`])
/// and neither arrived nor warmed, each with how soon it is needed; those asked for `Now` or
/// `Soon` (or sooner than before) since [`requests`] last took them; those asked for only `Later`,
/// in the order asked, waiting to be warmed, the one being warmed, and those warmed; those that
/// could not be had, each waiting to be fetched again; those asked for to be taken once (and by
/// nothing that holds them), and those of them arrived and not taken yet.
struct Asked {
    needs: BTreeMap<&'static str, Need>,
    fresh: Vec<&'static str>,
    warm: VecDeque<&'static str>,
    warming: Option<&'static str>,
    warmed: BTreeSet<&'static str>,
    failed: BTreeMap<&'static str, Failed>,
    once: BTreeSet<&'static str>,
    kept: BTreeMap<&'static str, Vec<u8>>,
}

/// A lazy file that could not be had ([`refused`]): how many times in a row, and when the loader
/// fetches it again (none: it is on its way again).
struct Failed {
    times: u32,
    again: Option<f64>,
}

static ASKED: Mutex<Asked> = Mutex::new(Asked {
    needs: BTreeMap::new(),
    fresh: Vec::new(),
    warm: VecDeque::new(),
    warming: None,
    warmed: BTreeSet::new(),
    failed: BTreeMap::new(),
    once: BTreeSet::new(),
    kept: BTreeMap::new(),
});

fn asked() -> std::sync::MutexGuard<'static, Asked> {
    ASKED.lock().unwrap_or_else(|e| e.into_inner())
}

/// How many lazy files have arrived in this process ([`arrivals`]).
static ARRIVED: AtomicU64 = AtomicU64::new(0);

/// The process's data, once set.
pub fn get() -> Option<&'static Pack> {
    PACK.get()
}

/// The fingerprint of the process's [`MAIN`] part, once its data is set.
pub fn fingerprint() -> Option<u64> {
    get()?.fingerprint(MAIN)
}

/// Have file `path` of the process's data, `need` as soon: a lazy file a browser does not hold
/// yet is fetched (by what takes the [`requests`]: the client's loader) and, asked for `Now` or
/// `Soon`, held and readable once it has [`arrive`]d; asked for `Later`, only warmed into the
/// browser's cache ([`warmed`]), never readable until it is asked for sooner. A file is asked for
/// once, when the need for it appears: the loader sees it through, fetching it again itself if it
/// cannot be had ([`refused`]). Asking for a file held already (every file, natively), one asked
/// for as soon already, one warmed already (`Later`), or one the data does not have, does nothing;
/// asking sooner for one waiting to be fetched again only makes it as urgent when it is.
pub fn request(path: &str, need: Need) {
    ask(path, need, false);
}

/// Have lazy file `path` of the process's data `need` as soon, as [`request`] does, but not held:
/// once it has arrived its bytes are handed to the first [`take`] and dropped, never readable
/// otherwise (unless something [`request`]s it too: then it is held). What a reader that copies a
/// heavy file elsewhere (to the GPU) asks for. Asking for it again while it waits to be taken does
/// nothing; once taken, it is fetched again. Natively it does nothing: [`take`] reads the file.
pub fn request_once(path: &str, need: Need) {
    ask(path, need, true);
}

fn ask(path: &str, need: Need, once: bool) {
    let Some(pack) = get() else { return };
    let Some((&path, entry)) = pack.files.get_key_value(path) else { return };
    if entry.part != LAZY || pack.root.is_some() || entry.held.get().is_some() {
        return;
    }
    let mut asked = asked();
    if !once {
        asked.once.remove(path);
    } else if asked.kept.contains_key(path) {
        return;
    } else if !asked.needs.contains_key(path) {
        asked.once.insert(path);
    }
    if need == Need::Later && asked.warmed.contains(path) {
        return;
    }
    if asked.needs.get(path).is_some_and(|&was| was <= need) {
        return;
    }
    asked.needs.insert(path, need);
    if need == Need::Later {
        asked.warm.push_back(path);
    } else if !asked.failed.contains_key(path) {
        asked.fresh.push(path);
    }
}

/// A lazy file to fetch ([`requests`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub path: &'static str,
    /// Where it is served, relative to the page ([`url`]).
    pub url: String,
    /// `Now` or `Soon`: fetched and handed over ([`arrive`], [`refused`]). `Later`: only fetched
    /// into the browser's cache, its bytes dropped ([`warmed`]).
    pub need: Need,
}

/// The files to fetch now, `now_ms` on the loader's clock, the most urgent first: those asked for
/// `Now` or `Soon` ([`request`]) since this was last called, and those that could not be had whose
/// wait is over ([`refused`]), each once at the soonest it was asked for; then, while no file asked
/// for sooner is on its way and none is being warmed, the next file asked for only `Later` (in the
/// order asked): one at a time, the next once this one is [`warmed`].
pub fn requests(now_ms: f64) -> Vec<Request> {
    let Some(pack) = get() else { return Vec::new() };
    let mut asked = asked();
    let mut due = std::mem::take(&mut asked.fresh);
    for (&path, failed) in &mut asked.failed {
        if failed.again.is_some_and(|at| at <= now_ms) {
            failed.again = None;
            due.push(path);
        }
    }
    due.sort_unstable();
    due.dedup();
    let mut out: Vec<Request> = due
        .into_iter()
        .filter_map(|path| Some(Request { path, url: pack.url(path)?, need: *asked.needs.get(path)? }))
        .collect();
    out.sort_by_key(|request| request.need);
    let sooner_on_its_way = |asked: &Asked| {
        asked.needs.iter().any(|(path, &need)| {
            need < Need::Later && asked.failed.get(path).is_none_or(|failed| failed.again.is_none())
        })
    };
    if asked.warming.is_none() && !asked.warm.is_empty() && !sooner_on_its_way(&asked) {
        // Those asked for sooner since are fetched as such, those had since not at all.
        while let Some(path) = asked.warm.pop_front() {
            if asked.needs.get(path) == Some(&Need::Later)
                && let Some(url) = pack.url(path)
            {
                asked.warming = Some(path);
                out.push(Request { path, url, need: Need::Later });
                break;
            }
        }
    }
    out
}

/// Lazy file `path`, fetched ([`requests`]): readable from now on ([`Pack::arrive`]), or, asked
/// for only once ([`request_once`]), there to be [`take`]n; counted among the [`arrivals`] either
/// way.
pub fn arrive(path: &str, bytes: Vec<u8>) -> Result<(), String> {
    let pack = get().ok_or("the game's data is installed before a file of it arrives")?;
    let mut asked = asked();
    if asked.once.contains(path) {
        let (path, _) = pack.fetched(path, &bytes)?;
        asked.once.remove(path);
        asked.kept.insert(path, bytes);
    } else {
        pack.arrive(path, bytes)?;
    }
    asked.needs.remove(path);
    asked.failed.remove(path);
    if asked.warming.is_some_and(|warming| warming == path) {
        asked.warming = None;
    }
    ARRIVED.fetch_add(1, Ordering::Release);
    Ok(())
}

/// Lazy file `path`, handed to the loader `Later` ([`requests`]), is in the browser's cache now (or
/// could not be had: a warm is tried once, or not at all on a connection that saves data): its
/// bytes are not kept, it is not readable, and asking for it `Later` again fetches nothing; asked
/// for sooner, it is fetched again (from that cache) and held. The next file asked for `Later` may
/// go out. One asked for sooner while it was being warmed is still had as asked.
pub fn warmed(path: &str) {
    let mut asked = asked();
    if asked.warming.is_some_and(|warming| warming == path) {
        asked.warming = None;
    }
    let Some((&path, &need)) = asked.needs.get_key_value(path) else { return };
    if need == Need::Later {
        asked.needs.remove(path);
        asked.warmed.insert(path);
    }
}

/// The bytes of file `path` of the process's data, handed over and not kept: in a browser, those
/// of a lazy file asked for once ([`request_once`]) that has arrived, once (then they are gone, and
/// asking for it once again fetches it again); a copy of a file held (installed with its part, or
/// arrived for [`request`]); else nothing yet. Natively the file read from the data directory now,
/// not kept ([`Pack::take`]).
pub fn take(path: &str) -> Option<Vec<u8>> {
    let pack = get()?;
    let kept = asked().kept.remove(path);
    kept.or_else(|| pack.take(path))
}

/// Lazy file `path`, asked for `Now` or `Soon`, could not be had at `now_ms` on the loader's clock
/// (the server not reached, an error, bytes that are not it; a warm that fails is [`warmed`]
/// instead): it stays wanted, and the loader fetches it again itself once
/// [`RETRY_MS`] have passed ([`requests`]), twice as long after each failure in a row, up to
/// [`RETRY_MAX_MS`]. Asking for it meanwhile fetches nothing sooner, so however often its readers
/// ask, a file that keeps failing is fetched a few times a minute at most.
pub fn refused(path: &str, now_ms: f64) {
    let mut asked = asked();
    let Some((&path, _)) = asked.needs.get_key_value(path) else { return };
    let failed = asked.failed.entry(path).or_insert(Failed { times: 0, again: None });
    failed.times += 1;
    let wait = RETRY_MS * 2f64.powi(failed.times.min(16) as i32 - 1);
    failed.again = Some(now_ms + wait.min(RETRY_MAX_MS));
}

/// How many lazy files have arrived in this process so far ([`arrive`], held or there to be
/// [`take`]n; never one only [`warmed`]): what a reader waiting on one compares with the count it
/// last saw, to look again only once something has arrived rather than every frame. Natively it
/// stays 0: every file is read from disk when it is first read.
pub fn arrivals() -> u64 {
    ARRIVED.load(Ordering::Acquire)
}

/// Where lazy file `path` of the process's data is served, relative to the page ([`Pack::url`]).
pub fn url(path: &str) -> Option<String> {
    get()?.url(path)
}

/// Set the process's data from the parts a browser fetched (each one [`Pack::encode`] wrote).
pub fn install(parts: Vec<Vec<u8>>) -> Result<&'static Pack, String> {
    let mut pack = Pack::default();
    for part in parts {
        pack.merge(Pack::decode(part)?)?;
    }
    if pack.fingerprint(MAIN).is_none() {
        return Err(format!("data pack: part `{MAIN}` is missing"));
    }
    set(pack)
}

/// Set the process's data from data directory `root` ([`Pack::read`]); the data already set, if
/// it was read from `root` too (several servers in one process, as tests run them).
#[cfg(not(target_arch = "wasm32"))]
pub fn load(root: &std::path::Path) -> Result<&'static Pack, String> {
    let root = std::fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let _setting = SETTING.lock().unwrap_or_else(|e| e.into_inner());
    if PACK.get().is_none() {
        let pack = Pack::read(&root)?;
        let _ = ROOT.set(root.clone());
        let _ = PACK.set(pack);
    }
    let pack = PACK.get().unwrap();
    match ROOT.get() {
        Some(set) if *set == root => Ok(pack),
        Some(set) => Err(format!("the game's data is read from {} already, not {}", set.display(), root.display())),
        None => Err("the game's data is installed already".to_string()),
    }
}

/// The process's data, read from `default_root` if nothing set it yet (a tool's or a test's: the
/// game's own data directory, where it was built). In a browser it must have been installed.
pub fn get_or_load(default_root: &str) -> &'static Pack {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(pack) = PACK.get() {
            return pack;
        }
        let _setting = SETTING.lock().unwrap_or_else(|e| e.into_inner());
        if PACK.get().is_none() {
            let root = std::path::Path::new(default_root);
            let pack = Pack::read(root).unwrap_or_else(|e| panic!("game data: {e}"));
            let _ = ROOT.set(std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()));
            let _ = PACK.set(pack);
        }
        PACK.get().unwrap()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = default_root;
        PACK.get().expect("the game's data is installed before anything reads it (`integra_data::install`)")
    }
}

fn set(pack: Pack) -> Result<&'static Pack, String> {
    let _setting = SETTING.lock().unwrap_or_else(|e| e.into_inner());
    PACK.set(pack).map_err(|_| "the game's data is set already".to_string())?;
    Ok(PACK.get().unwrap())
}

#[cfg(not(target_arch = "wasm32"))]
fn walk(
    root: &std::path::Path,
    dir: &std::path::Path,
    found: &mut Vec<(String, std::path::PathBuf)>,
) -> Result<(), String> {
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_dir() {
            walk(root, &path, found)?;
        } else {
            let relative = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            found.push((relative, path));
        }
    }
    Ok(())
}

/// Every file of `files` read once and stamped, the work shared among the machine's cores.
#[cfg(not(target_arch = "wasm32"))]
fn stamp_all(files: &[(String, std::path::PathBuf, &'static str)]) -> Result<Vec<Stamp>, String> {
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let stamps = one_at_a_time(files.len(), threads, |i| {
        let absolute = &files[i].1;
        let bytes = std::fs::read(absolute).map_err(|e| format!("{}: {e}", absolute.display()))?;
        Ok(Stamp::of(&bytes))
    });
    stamps.into_iter().collect()
}

/// What `work` gives for each of `0..count`, in order. Each of `threads` threads takes the next one
/// when it is done with its last, so that a few long ones (a game's largest files lie side by side)
/// leave no other thread idle.
#[cfg(not(target_arch = "wasm32"))]
fn one_at_a_time<T: Send>(count: usize, threads: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let take = || Some(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).filter(|&i| i < count);
    let mut done: Vec<(usize, T)> = std::thread::scope(|scope| {
        let working: Vec<_> = (0..threads.min(count))
            .map(|_| scope.spawn(|| std::iter::from_fn(take).map(|i| (i, work(i))).collect::<Vec<_>>()))
            .collect();
        working.into_iter().flat_map(|thread| thread.join().expect("a thread's share of the work")).collect()
    });
    done.sort_unstable_by_key(|&(i, _)| i);
    done.into_iter().map(|(_, value)| value).collect()
}

fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn hash(bytes: &[u8]) -> u64 {
    xxhash_rust::xxh3::xxh3_64(bytes)
}

fn leak(bytes: Vec<u8>) -> &'static [u8] {
    Box::leak(bytes.into_boxed_slice())
}

#[cfg(not(target_arch = "wasm32"))]
fn leak_str(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

struct Cursor {
    blob: &'static [u8],
    at: usize,
}

impl Cursor {
    fn take(&mut self, n: usize) -> Result<&'static [u8], String> {
        let out = self.at.checked_add(n).and_then(|end| self.blob.get(self.at..end)).ok_or("data pack: truncated")?;
        self.at += n;
        Ok(out)
    }

    fn count(&mut self) -> Result<usize, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()) as usize)
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn blob(&mut self) -> Result<&'static [u8], String> {
        let n = self.count()?;
        self.take(n)
    }
}

#[cfg(test)]
mod tests;
