//! Keyed definitions: a definition table whose rows are each their own content node, named by a
//! stable id, so a world holds exactly the definitions it needs and changes them one at a time.
//!
//! A game's content grows without bound (skills, monster kinds, props, places): a world must not
//! hold, nor a client be sent, every one of them. A table registered with
//! [`SchemaBuilder::definitions`](crate::SchemaBuilder::definitions) is held as one node naming
//! one child per [`Definition`], ordered by [`DefId`]; each child carries its key (the file id it
//! was written as), its row (the plain bytes the rules read) and its source (the text it was
//! written in, which whatever presents it parses). Adding or taking away a definition makes one
//! node and a new table node; a client already holding the others is sent only that one (see
//! [`content::missing`]).
//!
//! **Stable ids.** A definition is named everywhere (components, records, other definitions) by
//! the [`DefId`] of its key, the same on every build and in every world, never by a position.
//! Two keys of one table whose ids are equal are refused where they meet ([`World::put_defs`]).
//!
//! **Where it came from** ([`Provenance`]): the game's data files, which the game can give again
//! whenever a world needs the definition back, or the world itself (made there by a tool), which
//! only the world has.
//!
//! Reading is as cheap as a dense table's: [`World::defs`] resolves the world's tables through the
//! store's memo and hands out a shared index; a lookup is a binary search over the ids.
//!
//! **What a world holds** is worked out, not listed: see [`crate::closure`]. Each keyed table has
//! a [`Library`] (where the game gives a definition by id) and each definition says which others it
//! names ([`Def::needs`]); a driver puts in what the world's state comes to need and takes away
//! what it stopped needing, between ticks.
//!
//! **An absent id is no error.** A lookup of an id the world does not hold is `None`, and a rule
//! meeting one does nothing. In a debug build each such lookup is noted ([`take_misses`]), so a
//! test can say no rule ever met one.

use std::any::Any;
use std::cell::RefCell;
use std::fmt;
use std::sync::{Arc, OnceLock};

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::component::Component;
use crate::content::{self, ContentHash, Node};
use integra_math::hash::Fnv64;
use crate::world::World;

/// The stable name of a definition: the low 32 bits of the FNV-1a hash of its key. Zero is none.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Pod, Zeroable, Serialize, Deserialize)]
#[repr(transparent)]
#[serde(transparent)]
pub struct DefId(pub u32);

impl DefId {
    pub const NONE: DefId = DefId(0);

    /// The id of the definition keyed `key` (never [`DefId::NONE`]).
    pub fn of(key: &str) -> DefId {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in key.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        match h as u32 {
            0 => DefId(1),
            id => DefId(id),
        }
    }

    pub fn is_none(self) -> bool {
        self == Self::NONE
    }

    /// `Some(self)` unless it is none.
    pub fn some(self) -> Option<DefId> {
        (!self.is_none()).then_some(self)
    }
}

impl fmt::Debug for DefId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "def:{:08x}", self.0)
    }
}

/// A row type held as keyed definitions.
pub trait Def: Component {
    /// The definitions this one (`id`) names (of its own table or another's): what a world
    /// holding it must hold too ([`crate::closure`]). The default names none.
    fn needs(&self, _id: DefId, _needs: &mut crate::closure::Needs) {}
}

/// Where the game gives definition `id` of `T` from its own files, if it has one: what a world
/// that needs a definition it does not hold is given ([`crate::closure`]). Must depend on nothing
/// but its argument and the game's data.
pub type Library<T> = fn(DefId) -> Option<Draft<T>>;

/// A library that has nothing (a table only tools fill).
pub fn no_library<T>(_: DefId) -> Option<Draft<T>> {
    None
}

/// Where a definition came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provenance {
    /// The game's data files: the game can give it again.
    Data,
    /// Made in the world (a tool): only the world has it.
    World,
}

/// One definition of a world, without its row: its id, key, provenance and source.
pub struct Definition {
    pub id: DefId,
    pub key: Box<str>,
    pub provenance: Provenance,
    /// The node it is.
    pub node: ContentHash,
    bytes: Arc<[u8]>,
    source_at: usize,
    parsed: OnceLock<Box<dyn Any + Send + Sync>>,
}

impl Definition {
    /// The text it was written in.
    pub fn source(&self) -> &str {
        // Checked when it was decoded.
        std::str::from_utf8(&self.bytes[self.source_at..]).unwrap_or_default()
    }

    /// What the game makes of it (`parse` of it, which must be a pure function of its key and
    /// source), made the first time anyone asks and kept with it, once per process: what reads
    /// more of a definition than its row (a name, a model, a sound) parses it once. A definition
    /// is parsed as one type only.
    pub fn parsed<P: Any + Send + Sync>(&self, parse: impl FnOnce(&Definition) -> P) -> &P {
        self.parsed
            .get_or_init(|| Box::new(parse(self)))
            .downcast_ref::<P>()
            .unwrap_or_else(|| panic!("`{}` is parsed as another type", self.key))
    }
}

impl fmt::Debug for Definition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}({:?}, {:?})", self.key, self.id, self.provenance)
    }
}

/// What a definition is made from ([`World::put_defs`]).
#[derive(Clone, Debug)]
pub struct Draft<T> {
    pub key: String,
    pub provenance: Provenance,
    pub row: T,
    pub source: String,
}

impl<T: Component> Draft<T> {
    /// The draft as plain bytes, of a table not named by its type.
    pub(crate) fn raw(&self) -> RawDraft {
        RawDraft { key: self.key.clone(), row: bytemuck::bytes_of(&self.row).to_vec(), source: self.source.clone() }
    }

    /// The node this draft makes as a definition: what its [`Definition::node`] is once it is put
    /// in a world, so what is worked out from a definition can be kept by it, whether it came
    /// from a world or from the game's files.
    pub fn node(&self) -> ContentHash {
        content::hash_of(&[], &definition_bytes(&self.key, self.provenance, &self.row, &self.source))
    }
}

/// A draft from the game's data whose row is plain bytes: what moves a definition into a world
/// without naming its type (a [`Library`]'s, carried by the closure's op).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawDraft {
    pub key: String,
    pub row: Vec<u8>,
    pub source: String,
}

impl RawDraft {
    /// As a draft of `T`, from the game's data (what [`Needed::incoming`] holds, read as its
    /// table's rows). Refused if its row is not one of `T`.
    ///
    /// [`Needed::incoming`]: crate::Needed::incoming
    pub fn typed<T: Component>(self) -> Result<Draft<T>, String> {
        if self.row.len() != size_of::<T>() {
            return Err(format!("{} `{}`: a row is {} bytes, not {}", T::NAME, self.key, size_of::<T>(), self.row.len()));
        }
        let row = bytemuck::pod_read_unaligned(&self.row);
        Ok(Draft { key: self.key, provenance: Provenance::Data, row, source: self.source })
    }
}

/// The longest a key may be, bytes.
pub const MAX_KEY: usize = 255;

/// How many absent lookups a thread notes before it only counts them.
const MAX_MISSES: usize = 64;

thread_local! {
    /// The absent ids this thread looked up since it last asked ([`take_misses`]), and how many
    /// more there were.
    static MISSES: RefCell<(Vec<(&'static str, DefId)>, usize)> = const { RefCell::new((Vec::new(), 0)) };
}

/// Note a lookup of `id` (of table `table`) that found nothing.
#[inline]
fn missed(table: &'static str, id: DefId) {
    if cfg!(debug_assertions) && !id.is_none() {
        MISSES.with_borrow_mut(|(misses, more)| {
            if misses.len() < MAX_MISSES {
                misses.push((table, id));
            } else {
                *more += 1;
            }
        });
    }
}

/// The ids this thread looked up ([`Defs::get`], [`Defs::entry`], [`Defs::definition`]) that the
/// definitions asked did not hold, each with its table, since it last asked, and how many more
/// there were than are listed: in a debug build only (a release build notes none). A rule meeting
/// an absent id does nothing; a test asks this to say no rule did.
pub fn take_misses() -> (Vec<(&'static str, DefId)>, usize) {
    MISSES.with_borrow_mut(std::mem::take)
}

/// The tag a definition node of `T` starts with.
fn def_tag<T: Component>() -> u64 {
    let mut h = Fnv64::new();
    h.write(b"def ");
    h.write(T::NAME.as_bytes());
    h.write(&T::VERSION.to_le_bytes());
    h.write(&(size_of::<T>() as u64).to_le_bytes());
    h.finish()
}

/// The tag a keyed table node of `T` is.
pub(crate) fn keyed_tag<T: Component>() -> u64 {
    let mut h = Fnv64::new();
    h.write(b"defs ");
    h.write(T::NAME.as_bytes());
    h.write(&T::VERSION.to_le_bytes());
    h.write(&(size_of::<T>() as u64).to_le_bytes());
    h.finish()
}

/// The bytes of a definition node.
fn definition_bytes<T: Component>(key: &str, provenance: Provenance, row: &T, source: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(10 + key.len() + size_of::<T>() + source.len());
    bytes.extend_from_slice(&def_tag::<T>().to_le_bytes());
    bytes.push(provenance as u8);
    bytes.push(key.len() as u8);
    bytes.extend_from_slice(key.as_bytes());
    bytes.extend_from_slice(bytemuck::bytes_of(row));
    bytes.extend_from_slice(source.as_bytes());
    bytes
}

/// Keep a definition as a node; its name.
fn put_definition<T: Component>(key: &str, provenance: Provenance, row: &T, source: &str) -> ContentHash {
    content::put(&[], definition_bytes(key, provenance, row, source))
}

/// A definition node, decoded.
struct Decoded<T> {
    def: Arc<Definition>,
    row: T,
}

fn decode_definition<T: Component>(hash: ContentHash, node: &Node) -> Option<Decoded<T>> {
    let bytes = &node.bytes;
    if !node.children.is_empty() || u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?) != def_tag::<T>() {
        return None;
    }
    let provenance = match *bytes.get(8)? {
        0 => Provenance::Data,
        1 => Provenance::World,
        _ => return None,
    };
    let key_len = *bytes.get(9)? as usize;
    let key = std::str::from_utf8(bytes.get(10..10 + key_len)?).ok()?;
    let row_at = 10 + key_len;
    let source_at = row_at + size_of::<T>();
    let row: T = bytemuck::pod_read_unaligned(bytes.get(row_at..source_at)?);
    std::str::from_utf8(&bytes[source_at..]).ok()?;
    let def = Definition {
        id: DefId::of(key),
        key: key.into(),
        provenance,
        node: hash,
        bytes: node.bytes.clone(),
        source_at,
        parsed: OnceLock::new(),
    };
    Some(Decoded { def: Arc::new(def), row })
}

fn decoded_child<T: Component>(hash: ContentHash) -> Option<Arc<Decoded<T>>> {
    content::decoded(hash, |node| decode_definition::<T>(hash, node))
}

/// A keyed table node of `T`, decoded: its definitions ordered by id.
pub(crate) struct Index<T> {
    ids: Vec<DefId>,
    rows: Vec<T>,
    defs: Vec<Arc<Definition>>,
}

impl<T> Index<T> {
    /// The row of definition `id`, if held.
    pub(crate) fn row(&self, id: DefId) -> Option<&T> {
        self.ids.binary_search(&id).ok().map(|i| &self.rows[i])
    }

    /// Every definition held: its id, key and provenance, by id.
    pub(crate) fn held(&self) -> Vec<crate::table::Held> {
        self.defs.iter().map(|d| (d.id, d.key.clone(), d.provenance)).collect()
    }
}

pub(crate) fn decode_index<T: Component>(node: &Node) -> Option<Index<T>> {
    if *node.bytes != keyed_tag::<T>().to_le_bytes() {
        return None;
    }
    let mut index = Index {
        ids: Vec::with_capacity(node.children.len()),
        rows: Vec::with_capacity(node.children.len()),
        defs: Vec::with_capacity(node.children.len()),
    };
    for &child in node.children.iter() {
        let d = decoded_child::<T>(child)?;
        index.ids.push(d.def.id);
        index.rows.push(d.row);
        index.defs.push(d.def.clone());
    }
    Some(index)
}

/// The node of a keyed table of `T` holding `children` (definition nodes, ordered by id).
pub(crate) fn put_index<T: Component>(children: &[ContentHash]) -> ContentHash {
    content::put(children, keyed_tag::<T>().to_le_bytes().to_vec())
}

/// A world's definitions of `T`, as [`World::defs`] reads them: shared, ordered by id.
pub struct Defs<T>(Arc<Index<T>>);

impl<T> Clone for Defs<T> {
    fn clone(&self) -> Self {
        Defs(self.0.clone())
    }
}

impl<T> Default for Defs<T> {
    fn default() -> Self {
        Defs(Arc::new(Index { ids: Vec::new(), rows: Vec::new(), defs: Vec::new() }))
    }
}

impl<T: fmt::Debug> fmt::Debug for Defs<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.0.defs.iter().map(|d| &d.key).zip(&self.0.rows)).finish()
    }
}

impl<T: Component> Defs<T> {
    /// Definitions made from `drafts` outside any world (a game's own catalog of its files), read
    /// as a world's are. Refused if a key is too long or two keys share an id.
    pub fn from_drafts(drafts: impl IntoIterator<Item = Draft<T>>) -> Result<Defs<T>, String> {
        let mut all: Vec<(Arc<Definition>, T)> = Vec::new();
        for d in drafts {
            if d.key.is_empty() || d.key.len() > MAX_KEY {
                return Err(format!("{}: a key is 1 to {MAX_KEY} bytes, not `{}`", T::NAME, d.key));
            }
            let bytes = definition_bytes(&d.key, d.provenance, &d.row, &d.source);
            let hash = content::hash_of(&[], &bytes);
            let node = Node { bytes: bytes.into(), children: Arc::new([]) };
            let decoded = decode_definition::<T>(hash, &node).expect("a definition made here decodes");
            all.push((decoded.def, decoded.row));
        }
        all.sort_by_key(|(d, _)| d.id);
        if let Some(w) = all.windows(2).find(|w| w[0].0.id == w[1].0.id) {
            return Err(format!("{}: `{}` and `{}` have the same id {:?}", T::NAME, w[0].0.key, w[1].0.key, w[0].0.id));
        }
        Ok(Defs(Arc::new(Index {
            ids: all.iter().map(|(d, _)| d.id).collect(),
            rows: all.iter().map(|(_, r)| *r).collect(),
            defs: all.into_iter().map(|(d, _)| d).collect(),
        })))
    }

    /// Definition `id` as a draft: what puts it in a world as it is here.
    pub fn draft(&self, id: DefId) -> Option<Draft<T>> {
        let (def, row) = self.entry(id)?;
        Some(Draft { key: def.key.to_string(), provenance: def.provenance, row: *row, source: def.source().to_string() })
    }
}

impl<T: Component> Defs<T> {
    /// Where definition `id` is, noting a miss ([`take_misses`]).
    fn found(&self, id: DefId) -> Option<usize> {
        let at = self.position(id);
        if at.is_none() {
            missed(T::NAME, id);
        }
        at
    }

    /// The row of definition `id`.
    pub fn get(&self, id: DefId) -> Option<&T> {
        self.found(id).map(|i| &self.0.rows[i])
    }

    /// Definition `id`: its key, provenance and source.
    pub fn definition(&self, id: DefId) -> Option<&Definition> {
        self.found(id).map(|i| &*self.0.defs[i])
    }

    /// Definition `id` with its row.
    pub fn entry(&self, id: DefId) -> Option<(&Definition, &T)> {
        self.found(id).map(|i| (&*self.0.defs[i], &self.0.rows[i]))
    }

    /// The key of definition `id`.
    pub fn key(&self, id: DefId) -> Option<&str> {
        self.definition(id).map(|d| &*d.key)
    }
}

impl<T> Defs<T> {
    fn position(&self, id: DefId) -> Option<usize> {
        if id.is_none() {
            return None;
        }
        self.0.ids.binary_search(&id).ok()
    }

    /// The definition keyed `key`: its id and row.
    pub fn by_key(&self, key: &str) -> Option<(DefId, &T)> {
        let i = self.position(DefId::of(key))?;
        (*self.0.defs[i].key == *key).then(|| (self.0.ids[i], &self.0.rows[i]))
    }

    /// The row of definition `id` if these definitions hold it, asked as a probe: a rule that
    /// expects it to be there reads [`Defs::get`], which notes it when it is not.
    pub fn held(&self, id: DefId) -> Option<&T> {
        self.position(id).map(|i| &self.0.rows[i])
    }

    pub fn contains(&self, id: DefId) -> bool {
        self.position(id).is_some()
    }

    /// Every definition's id and row, ordered by id.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (DefId, &T)> + '_ {
        self.0.ids.iter().copied().zip(self.0.rows.iter())
    }

    /// Every definition with its row, ordered by id.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = (&Definition, &T)> + '_ {
        self.0.defs.iter().map(|d| &**d).zip(self.0.rows.iter())
    }

    /// Every id, ascending.
    pub fn ids(&self) -> &[DefId] {
        &self.0.ids
    }

    pub fn len(&self) -> usize {
        self.0.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.ids.is_empty()
    }

    /// These definitions with every row made `f` of it (a game's effective view of them).
    pub fn map(&self, f: impl FnMut(&T) -> T) -> Defs<T> {
        Defs(Arc::new(Index {
            ids: self.0.ids.clone(),
            rows: self.0.rows.iter().map(f).collect(),
            defs: self.0.defs.clone(),
        }))
    }

    /// Whether `other` is these very definitions (not a copy): for memos keyed by a world's.
    pub fn same(&self, other: &Defs<T>) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The JSON of a keyed table: an object of rows by key, in id order.
pub(crate) fn index_json<T: Component>(index: &Index<T>) -> Value {
    let mut out = Map::new();
    for (def, row) in index.defs.iter().zip(&index.rows) {
        out.insert(def.key.to_string(), serde_json::to_value(row).unwrap_or(Value::Null));
    }
    Value::Object(out)
}

/// The keyed table node `current` (of `T`) with the rows `json` (an object of rows by key) names
/// put in: each key must be one of its definitions; its key, provenance and source stay.
pub(crate) fn index_from_json<T: Component>(json: Value, current: ContentHash) -> Result<ContentHash, String> {
    let Value::Object(rows) = json else {
        return Err(format!("{}: a keyed table is an object of rows by key", T::NAME));
    };
    let node = content::get(current).ok_or_else(|| format!("{}: the world's table is not here", T::NAME))?;
    let mut children = node.children.to_vec();
    for (key, row) in rows {
        let row: T = serde_json::from_value(row).map_err(|e| format!("{} `{key}`: {e}", T::NAME))?;
        let id = DefId::of(&key);
        let at = children
            .iter()
            .position(|&c| decoded_child::<T>(c).is_some_and(|d| d.def.id == id && *d.def.key == *key))
            .ok_or_else(|| format!("{} has no `{key}`", T::NAME))?;
        let d = decoded_child::<T>(children[at]).expect("decoded above");
        children[at] = put_definition(&d.def.key, d.def.provenance, &row, d.def.source());
    }
    Ok(put_index::<T>(&children))
}

impl World {
    /// The world's definitions of `T` (none if none was put). Panics if `T` is not a keyed table
    /// of this world's schema, or if the world names tables this process does not have.
    pub fn defs<T: Def>(&self) -> Defs<T> {
        let index = self.schema.table_index::<T>();
        match self.table_set() {
            Some(set) => Defs(
                set.tables[index]
                    .clone()
                    .downcast::<Index<T>>()
                    .unwrap_or_else(|_| panic!("`{}` is a dense table: read it with `World::table`", T::NAME)),
            ),
            None => Defs::default(),
        }
    }

    /// Put `drafts` among the world's definitions of `T`, each in place of one of the same key.
    /// Refused, changing nothing, if a key is too long or its id is another key's. Their ids.
    pub fn put_defs<T: Def>(&mut self, drafts: impl IntoIterator<Item = Draft<T>>) -> Result<Vec<DefId>, String> {
        let index = self.schema.table_index::<T>();
        let mut children = self.keyed_children::<T>(index);
        let mut ids = Vec::new();
        for d in drafts {
            if d.key.is_empty() || d.key.len() > MAX_KEY {
                return Err(format!("{}: a key is 1 to {MAX_KEY} bytes, not `{}`", T::NAME, d.key));
            }
            let id = DefId::of(&d.key);
            let node = put_definition(&d.key, d.provenance, &d.row, &d.source);
            match children.binary_search_by_key(&id, |(i, _)| *i) {
                Ok(at) => {
                    let old = decoded_child::<T>(children[at].1).expect("a world's definition decodes");
                    if *old.def.key != *d.key {
                        return Err(format!("{}: `{}` and `{}` have the same id {id:?}: rename one", T::NAME, old.def.key, d.key));
                    }
                    children[at].1 = node;
                }
                Err(at) => children.insert(at, (id, node)),
            }
            ids.push(id);
        }
        let nodes: Vec<ContentHash> = children.iter().map(|(_, n)| *n).collect();
        self.set_table_node(index, put_index::<T>(&nodes));
        Ok(ids)
    }

    /// Take definitions `ids` of `T` away from the world (those it has).
    pub fn remove_defs<T: Def>(&mut self, ids: &[DefId]) {
        let index = self.schema.table_index::<T>();
        let mut children = self.keyed_children::<T>(index);
        let before = children.len();
        children.retain(|(id, _)| !ids.contains(id));
        if children.len() != before {
            let nodes: Vec<ContentHash> = children.iter().map(|(_, n)| *n).collect();
            self.set_table_node(index, put_index::<T>(&nodes));
        }
    }

    /// Change the rows of the world's definitions of `T` by `edit` (keys, provenance and sources
    /// stay); a row `edit` leaves as it was makes no new node.
    pub fn edit_defs<T: Def>(&mut self, mut edit: impl FnMut(&Definition, &mut T)) {
        let index = self.schema.table_index::<T>();
        let children = self.keyed_children::<T>(index);
        let mut changed = false;
        let nodes: Vec<ContentHash> = children
            .iter()
            .map(|&(_, node)| {
                let d = decoded_child::<T>(node).expect("a world's definition decodes");
                let mut row = d.row;
                edit(&d.def, &mut row);
                if bytemuck::bytes_of(&row) == bytemuck::bytes_of(&d.row) {
                    return node;
                }
                changed = true;
                put_definition(&d.def.key, d.def.provenance, &row, d.def.source())
            })
            .collect();
        if changed {
            self.set_table_node(index, put_index::<T>(&nodes));
        }
    }

    /// The world's definitions of `T` brought to `build` (what a game's data files make of them
    /// now, each from [`Provenance::Data`]): each from the data the world holds, as `build` has
    /// it; those `build` no longer has, taken away; and those keyed `added` the world does not
    /// hold, put in from `build`. One the world made ([`Provenance::World`]) is kept, unless
    /// `build_wins` and `build` has one of its key, which takes its place. Refused, changing
    /// nothing, if a key of `build` has the id of another key the world holds. The keys of those
    /// that changed, sorted.
    pub fn follow_build<T: Def>(&mut self, build: &Defs<T>, added: &[&str], build_wins: bool) -> Result<Vec<String>, String> {
        let current = self.defs::<T>();
        let mut gone = Vec::new();
        let mut drafts = Vec::new();
        for (def, _) in current.entries() {
            match (def.provenance, build.position(def.id).map(|i| &*build.0.defs[i])) {
                (Provenance::Data, None) => gone.push(def.id),
                (Provenance::World, Some(_)) if !build_wins => {}
                (_, Some(b)) if b.node != def.node => drafts.extend(build.draft(def.id)),
                _ => {}
            }
        }
        for key in added {
            let id = DefId::of(key);
            if !current.contains(id) && build.by_key(key).is_some() {
                drafts.extend(build.draft(id));
            }
        }
        let mut changed: Vec<String> = gone.iter().filter_map(|&id| current.key(id)).map(str::to_string).collect();
        changed.extend(drafts.iter().map(|d| d.key.clone()));
        let index = self.schema.table_index::<T>();
        let before = self.table_node(index);
        self.remove_defs::<T>(&gone);
        if let Err(e) = self.put_defs(drafts) {
            self.set_table_node(index, before);
            return Err(e);
        }
        changed.sort();
        Ok(changed)
    }

    /// The definition nodes of keyed table `index` (of `T`), with their ids, ordered by id.
    fn keyed_children<T: Def>(&self, index: usize) -> Vec<(DefId, ContentHash)> {
        let node = self.table_node(index);
        let node = content::get(node).unwrap_or_else(|| panic!("the world's table `{}` is not here", T::NAME));
        node.children
            .iter()
            .map(|&c| (decoded_child::<T>(c).expect("a world's definition decodes").def.id, c))
            .collect()
    }
}
