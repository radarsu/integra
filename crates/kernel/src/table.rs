//! Definition tables: rows of plain data a world means but does not change in play (a game's
//! skills and cards, the elements' rules), kept as [`content`] instead of as components.
//!
//! Every client is sent its world each state, and everything a world holds costs, every state,
//! what it weighs: the server diffs it per client, the client restores and forks it. Tables of
//! definitions are most of a fresh world's bytes, and never change in play. So a world holds them
//! as content: each table a node (a tag naming its row type, then the rows as their plain bytes,
//! the canonical form a `Pod` row already has), and the world one [`Tables`] resource naming a
//! root node whose children are its tables, in the order the schema registers them
//! ([`SchemaBuilder::table`]). A snapshot carries that one hash; a client is sent the nodes once,
//! before the first state naming them, as all content is (see [`Game::content`], which must name
//! [`World::tables_root`]: the default does).
//!
//! **Read every tick, decoded once.** [`World::table`] resolves the root to its decoded tables
//! through the store's memo (`content::decoded`, keyed by hash) and keeps the last root resolved
//! on this thread, so a read is a resource lookup and an `Arc` clone: what follows from data that
//! never changes is computed once, not per question.
//!
//! **Still the world's.** A table can still be retuned between ticks or inside one (a dev tool,
//! `integra … --set table/<name>/<row>`, a test): [`World::set_table`] makes the new node and
//! points the world at a new root. That is deterministic, the same on a server and its clients,
//! and in a replay, and the world's hash covers the root, so the tables too.
//!
//! **Dense or keyed.** A table registered with [`SchemaBuilder::table`] is dense: one node of every
//! row, read by position ([`World::table`]), for small fixed vocabularies (the elements' rules).
//! One registered with [`SchemaBuilder::definitions`] is keyed ([`crate::def`]): one node per
//! definition, named by a stable id, read by it ([`World::defs`]), for content that grows without
//! bound and that a world holds only as much of as it needs.
//!
//! [`Game::content`]: crate::Game::content
//! [`SchemaBuilder::table`]: crate::SchemaBuilder::table
//! [`SchemaBuilder::definitions`]: crate::SchemaBuilder::definitions

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use integra_math::hash::Fnv64;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::closure::Needs;
use crate::component::{Component, Schema};
use crate::content::{self, ContentHash, Node};
use crate::def::{self, Def, DefId, Library, Provenance, RawDraft};
use crate::id::EntityId;
use crate::world::World;

/// The world's definition tables, as a resource: the content node whose children are its tables,
/// in the schema's order of them.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Tables {
    pub root: ContentHash,
}

impl Component for Tables {
    const NAME: &'static str = "kernel.Tables";
}

/// What the schema knows about one registered table.
pub struct TableInfo {
    pub name: &'static str,
    pub version: u32,
    /// The size of a row, bytes.
    pub size: usize,
    /// Held as keyed definitions ([`crate::def`]) rather than as a dense array of rows.
    pub keyed: bool,
    /// A setting ([`crate::setting`]): one document, not rows.
    pub setting: bool,
    pub(crate) type_id: TypeId,
    pub(crate) zero_json: fn() -> Value,
    /// The node of an empty table of it.
    pub(crate) empty: fn() -> ContentHash,
    pub(crate) decode: fn(ContentHash) -> Option<Erased>,
    pub(crate) to_json: fn(&Erased) -> Value,
    /// The table node `json` makes of the current one: a dense table's rows, all of them; a keyed
    /// table's rows by key, of definitions it has.
    pub(crate) from_json: fn(Value, ContentHash) -> Result<ContentHash, String>,
    /// What the closure asks of a keyed table ([`crate::closure`]); none for a dense one.
    pub(crate) definitions: Option<Keyed>,
}

/// A definition a table holds: its id, key and provenance.
pub(crate) type Held = (DefId, Box<str>, Provenance);

/// What the closure asks of a keyed table, without naming its type.
pub(crate) struct Keyed {
    /// Its library: the game's definition of an id, if it has one.
    pub(crate) library: Box<dyn Fn(DefId) -> Option<RawDraft> + Send + Sync>,
    /// What a row (as bytes) names ([`Def::needs`]).
    pub(crate) row_needs: fn(&[u8], DefId, &mut Needs),
    /// What the held definition of an id names, if the decoded table holds it (`false` if not).
    pub(crate) held_needs: fn(&Erased, DefId, &mut Needs) -> bool,
    /// Every definition the decoded table holds: its id, key and provenance, by id.
    pub(crate) held: fn(&Erased) -> Vec<Held>,
    /// Put drafts from the game's data in a world ([`World::put_defs`]).
    pub(crate) put: fn(&mut World, Vec<RawDraft>) -> Result<(), String>,
    /// Take definitions away from a world ([`World::remove_defs`]).
    pub(crate) remove: fn(&mut World, &[DefId]),
}

pub(crate) type Erased = Arc<dyn Any + Send + Sync>;

impl TableInfo {
    pub(crate) fn of<T: Component>() -> TableInfo {
        TableInfo {
            name: T::NAME,
            version: T::VERSION,
            size: size_of::<T>(),
            keyed: false,
            setting: false,
            type_id: TypeId::of::<T>(),
            zero_json: || serde_json::to_value(T::zeroed()).unwrap_or(Value::Null),
            empty: || put::<T>(&[]),
            decode: |hash| content::decoded(hash, rows::<T>).map(|rows| rows as Erased),
            to_json: |rows| match rows.downcast_ref::<Vec<T>>() {
                Some(rows) => serde_json::to_value(rows).unwrap_or(Value::Null),
                None => Value::Null,
            },
            from_json: |value, _| {
                let rows: Vec<T> = serde_json::from_value(value).map_err(|e| format!("{}: {e}", T::NAME))?;
                Ok(put(&rows))
            },
            definitions: None,
        }
    }

    pub(crate) fn keyed<T: Def>(library: Library<T>) -> TableInfo {
        TableInfo {
            name: T::NAME,
            version: T::VERSION,
            size: size_of::<T>(),
            keyed: true,
            setting: false,
            type_id: TypeId::of::<T>(),
            zero_json: || serde_json::to_value(T::zeroed()).unwrap_or(Value::Null),
            empty: || def::put_index::<T>(&[]),
            decode: |hash| content::decoded(hash, def::decode_index::<T>).map(|index| index as Erased),
            to_json: |index| match index.downcast_ref::<def::Index<T>>() {
                Some(index) => def::index_json(index),
                None => Value::Null,
            },
            from_json: def::index_from_json::<T>,
            definitions: Some(Keyed {
                library: Box::new(move |id| library(id).map(|d| d.raw())),
                row_needs: |row, id, needs| bytemuck::pod_read_unaligned::<T>(row).needs(id, needs),
                held_needs: |index, id, needs| {
                    let index = index.downcast_ref::<def::Index<T>>().expect("a keyed table decodes to its index");
                    match index.row(id) {
                        Some(row) => {
                            row.needs(id, needs);
                            true
                        }
                        None => false,
                    }
                },
                held: |index| index.downcast_ref::<def::Index<T>>().expect("a keyed table decodes to its index").held(),
                put: |world, drafts| {
                    let drafts = drafts.into_iter().map(RawDraft::typed::<T>).collect::<Result<Vec<_>, _>>()?;
                    world.put_defs(drafts).map(|_| ())
                },
                remove: |world, ids| world.remove_defs::<T>(ids),
            }),
        }
    }
}

/// The tag a table node of `T` starts with: its name, version and row size, so a node is read
/// only as the rows it holds (and two empty tables of different rows are different nodes).
fn tag<T: Component>() -> u64 {
    let mut h = Fnv64::new();
    h.write(b"table ");
    h.write(T::NAME.as_bytes());
    h.write(&T::VERSION.to_le_bytes());
    h.write(&(size_of::<T>() as u64).to_le_bytes());
    h.finish()
}

/// Keep `rows` as a table node; its name.
pub fn put<T: Component>(rows: &[T]) -> ContentHash {
    let mut bytes = Vec::with_capacity(8 + size_of_val(rows));
    bytes.extend_from_slice(&tag::<T>().to_le_bytes());
    bytes.extend_from_slice(bytemuck::cast_slice(rows));
    content::put(&[], bytes)
}

/// The rows a table node holds, if it is a table of `T`.
fn rows<T: Component>(node: &Node) -> Option<Vec<T>> {
    let (head, rows) = node.bytes.split_at_checked(8)?;
    if !node.children.is_empty()
        || u64::from_le_bytes(head.try_into().ok()?) != tag::<T>()
        || !rows.len().is_multiple_of(size_of::<T>())
    {
        return None;
    }
    Some(rows.chunks_exact(size_of::<T>()).map(bytemuck::pod_read_unaligned).collect())
}

/// A world's tables, decoded: one per schema table, in its order.
pub(crate) struct TableSet {
    pub(crate) tables: Vec<Erased>,
}

impl TableSet {
    fn decode(schema: &Schema, node: &Node) -> Option<TableSet> {
        if *node.bytes != schema.tables_fingerprint().to_le_bytes() || node.children.len() != schema.tables().len() {
            return None;
        }
        let tables = schema.tables().iter().zip(node.children.iter()).map(|(info, &h)| (info.decode)(h));
        Some(TableSet { tables: tables.collect::<Option<_>>()? })
    }
}

thread_local! {
    /// The root this thread resolved last: every world of a process names the same one, but for
    /// a retune.
    static LAST: RefCell<Option<(ContentHash, Arc<TableSet>)>> = const { RefCell::new(None) };
}

fn resolve(schema: &Schema, root: ContentHash) -> Arc<TableSet> {
    if let Some(set) = LAST.with_borrow(|last| last.as_ref().filter(|(h, _)| *h == root).map(|(_, s)| s.clone())) {
        return set;
    }
    let set = content::decoded(root, |node| TableSet::decode(schema, node)).unwrap_or_else(|| {
        panic!(
            "the world names definition tables {root:?} that this process does not have (or of another schema): \
             whatever restores a world must keep the content `Game::content` names"
        )
    });
    LAST.set(Some((root, set.clone())));
    set
}

/// One table of a world, as [`World::table`] reads it: its rows, shared.
pub struct Table<T>(Arc<Vec<T>>);

impl<T> Table<T> {
    pub fn to_vec(&self) -> Vec<T>
    where
        T: Clone,
    {
        self.0.as_ref().clone()
    }
}

/// Rows derived from a world's table (a game's effective view of them), shared the same way.
impl<T> From<Vec<T>> for Table<T> {
    fn from(rows: Vec<T>) -> Self {
        Table(Arc::new(rows))
    }
}

impl<T> Clone for Table<T> {
    fn clone(&self) -> Self {
        Table(self.0.clone())
    }
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Table(Arc::new(Vec::new()))
    }
}

impl<T: fmt::Debug> fmt::Debug for Table<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<T> Deref for Table<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<'a, T> IntoIterator for &'a Table<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl World {
    /// The world's table of `T` (empty if none was set). Panics if `T` is not a table of this
    /// world's schema, or if the world names tables this process does not have.
    pub fn table<T: Component>(&self) -> Table<T> {
        let index = self.schema.table_index::<T>();
        match self.table_set() {
            Some(set) => Table(
                set.tables[index]
                    .clone()
                    .downcast::<Vec<T>>()
                    .unwrap_or_else(|_| panic!("`{}` is keyed: read it with `World::defs`", T::NAME)),
            ),
            None => Table::default(),
        }
    }

    /// Make `rows` the world's table of `T`: a new node, and the world pointed at a new root.
    pub fn set_table<T: Component>(&mut self, rows: &[T]) {
        let index = self.schema.table_index::<T>();
        self.set_table_node(index, put(rows));
    }

    /// Change the world's table of `T` by `edit` ([`World::set_table`] with the rows edited).
    pub fn edit_table<T: Component>(&mut self, edit: impl FnOnce(&mut Vec<T>)) {
        let mut rows = self.table::<T>().to_vec();
        edit(&mut rows);
        self.set_table(&rows);
    }

    /// The root node naming the world's tables, if its schema has tables and any was set: what
    /// [`Game::content`](crate::Game::content) names for them.
    pub fn tables_root(&self) -> Option<ContentHash> {
        if self.schema.tables().is_empty() {
            return None;
        }
        self.get::<Tables>(EntityId::WORLD).map(|t| t.root)
    }

    /// The table called `name` as JSON, for tools: a dense table's rows as an array, a keyed
    /// table's as an object by key.
    pub fn table_json(&self, name: &str) -> Result<Value, String> {
        let index = self.schema.table_index_of_name(name).ok_or_else(|| format!("no table `{name}`"))?;
        Ok(match self.table_set() {
            Some(set) => (self.schema.tables()[index].to_json)(&set.tables[index]),
            None => Value::Array(Vec::new()),
        })
    }

    /// Set the table called `name` from JSON, for tools: a dense table's every row, as an array;
    /// some of a keyed table's rows, as an object by key (each a definition the world has).
    pub fn set_table_json(&mut self, name: &str, rows: Value) -> Result<(), String> {
        let index = self.schema.table_index_of_name(name).ok_or_else(|| format!("no table `{name}`"))?;
        let node = (self.schema.tables()[index].from_json)(rows, self.table_node(index))?;
        self.set_table_node(index, node);
        Ok(())
    }

    pub(crate) fn table_set(&self) -> Option<Arc<TableSet>> {
        let root = self.tables_root()?;
        Some(resolve(&self.schema, root))
    }

    /// The node of table `index` the world names (an empty one if it names no tables).
    pub(crate) fn table_node(&self, index: usize) -> ContentHash {
        match self.tables_root() {
            Some(root) => {
                content::get(root)
                    .unwrap_or_else(|| panic!("the world names definition tables {root:?} that this process does not have"))
                    .children[index]
            }
            None => (self.schema.tables()[index].empty)(),
        }
    }

    pub(crate) fn set_table_node(&mut self, index: usize, node: ContentHash) {
        let mut children: Vec<ContentHash> = match self.tables_root() {
            Some(root) => content::get(root)
                .unwrap_or_else(|| panic!("the world names definition tables {root:?} that this process does not have"))
                .children
                .to_vec(),
            None => self.schema.tables().iter().map(|info| (info.empty)()).collect(),
        };
        children[index] = node;
        let root = content::put(&children, self.schema.tables_fingerprint().to_le_bytes().to_vec());
        self.insert_resource(Tables { root });
    }
}
