//! **The closure**: which definitions a world holds, worked out from its state.
//!
//! A game's content grows without bound, and a world (one map, one instance) must hold only what
//! its live state can come to need: the skills its players carry and have learned, the kinds of
//! monster present and those its spawners can make, the props lying about, and whatever those
//! name in turn. So what a world holds is not listed but followed:
//!
//! - **Components name definitions.** A feature says, beside a component (or resource) of its
//!   own, which definitions one names ([`Rules::needs`](crate::Rules::needs)): a thrown kunai its
//!   skill, a spawner every kind it can make, a library every scroll on its shelves. Not only what
//!   is in use now, but what the next tick can put in use without a word from outside.
//! - **Definitions name definitions** ([`Def::needs`]): a skill the prop it conjures, a scroll
//!   the skill it teaches.
//! - **Records name definitions** ([`Rules::arrival_needs`](crate::Rules::arrival_needs)): what
//!   an arriving identity's record gives it when it joins.
//!
//! [`World::needed`] follows these from the world's state until nothing new turns up (each
//! definition is visited once, so loops end), reading each definition's row from the world if it
//! holds it, else from its table's [`Library`](crate::def::Library) (the game's own files).
//!
//! **Changed between ticks, as an op.** A driver keeps a [`Curator`] per world: before each tick
//! it works out what the world needs (and what that tick's arrivals need) and makes one op of the
//! difference ([`OP`]): definitions to put in, each with its row and its source, and definitions
//! to take away, each once it has gone unneeded for a grace (so a player stepping in and out costs
//! nothing). Working that out costs a tick only what was written in it: the curator reads again
//! the columns written since it last looked, and follows the closure again only when what they
//! name changed ([`Curator`]). The op enters the tick's input like any tool's, ahead of the others, so it is
//! recorded and replays bit for bit without the game's files, and the world's tables (and so
//! every client's) follow from it. A definition the world made itself
//! ([`Provenance::World`](crate::Provenance)) is never taken away.
//!
//! **Tick 0.** Whatever builds a world (a level) calls [`World::fill_definitions`] once it has
//! put its state in: the closure, put in at once.
//!
//! **One definition's closure.** [`Schema::needed_by`] follows the same edges from one definition
//! alone, with no world, from the libraries: what any world holding it must hold too (what an
//! author's tools weigh a piece of content by).
//!
//! **Entity by entity.** [`World::named`] says which entity names which definition, and
//! [`World::closure_of`] follows any seed through the definitions a world holds (and, if asked,
//! the libraries for those it does not): what a client that ranks what its view needs by how
//! near each entity is reads (`integra_web::assets`, this closure's mirror on the client).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::component::Schema;
use crate::def::{Def, DefId, Provenance, RawDraft};
use crate::id::EntityId;
use crate::input::Record;
use crate::table::Tables;
use crate::tool::Op;
use crate::world::World;

/// The definitions something names: what a [`Rules::needs`](crate::Rules::needs) function, a
/// [`Def::needs`] and a [`Rules::arrival_needs`](crate::Rules::arrival_needs) function add to.
pub struct Needs<'a> {
    schema: &'a Schema,
    /// Every id wanted, per table (the schema's order).
    wanted: Vec<BTreeSet<DefId>>,
    /// Those wanted whose own needs are not followed yet.
    frontier: Vec<(usize, DefId)>,
    /// Only listing what is named ([`Needs::listing`]): `wanted` is not kept.
    listing: bool,
}

impl<'a> Needs<'a> {
    pub(crate) fn new(schema: &'a Schema) -> Needs<'a> {
        Needs { schema, wanted: vec![BTreeSet::new(); schema.tables().len()], frontier: Vec::new(), listing: false }
    }

    /// Needs that only list, after what `named` holds, every definition named (none left out),
    /// in the order named and as often: what a [`Curator`] reads one column's names with.
    fn listing(schema: &'a Schema, named: Vec<(usize, DefId)>) -> Needs<'a> {
        Needs { schema, wanted: Vec::new(), frontier: named, listing: true }
    }

    /// Definition `id` of `T` is needed (none is nothing).
    pub fn add<T: Def>(&mut self, id: DefId) {
        self.add_at(self.schema.table_index::<T>(), id);
    }

    /// Definition `id` of the keyed table at `table` (the schema's order, as [`World::named`]
    /// reports it) is needed: [`Needs::add`] for a caller that holds the table by its place.
    pub fn add_at(&mut self, table: usize, id: DefId) {
        if !id.is_none() && (self.listing || self.wanted[table].insert(id)) {
            self.frontier.push((table, id));
        }
    }

    /// Every one of `ids` of `T` is needed.
    pub fn all<T: Def>(&mut self, ids: impl IntoIterator<Item = DefId>) {
        for id in ids {
            self.add::<T>(id);
        }
    }
}

/// What a world needs ([`World::needed`]), or one definition ([`Schema::needed_by`]).
#[derive(Debug, Default)]
pub struct Needed {
    /// Every definition needed, per table (the schema's order).
    pub wanted: Vec<BTreeSet<DefId>>,
    /// Those needed that the world does not hold (with no world: all of them), as its tables'
    /// libraries give them, each with its table, by table and id.
    pub incoming: Vec<(usize, DefId, RawDraft)>,
    /// Those needed that neither the world nor its table's library has, each with its table.
    pub missing: Vec<(usize, DefId)>,
}

impl World {
    /// The definitions this world needs ([module docs](self)): those its components name, those
    /// `extra` adds (an arrival's record), and every one those name in turn.
    pub fn needed(&self, extra: impl FnOnce(&mut Needs)) -> Needed {
        let schema = self.schema().clone();
        let mut needs = Needs::new(&schema);
        for n in schema.needs() {
            (n.walk)(self, &mut needs);
        }
        extra(&mut needs);
        self.followed(needs, true)
    }

    /// Every definition this world's components (and resources) name, each reported with the
    /// entity that names it ([`EntityId::WORLD`] for a resource), its table (the schema's order)
    /// and its id: what [`World::needed`] begins from, entity by entity. Only what is named
    /// directly (no [`Def::needs`] followed), in the order the schema registers what names
    /// ([`Rules::needs`](crate::Rules::needs)), each component's entities in id order, and as
    /// often as named: two entities naming one definition are both reported. What follows from
    /// it is [`World::closure_of`]'s.
    pub fn named(&self, visit: impl FnMut(EntityId, usize, DefId)) {
        self.named_where(|_| true, visit);
    }

    /// What the component at `column` (the schema's order, one of [`Schema::naming`]) names, as
    /// [`World::named`] reports it, and nothing else: what tells a change to what a column names
    /// from one to the rest of its rows (a monster's kind from where it is going), which its
    /// stamp does not ([`World::column_stamp`]).
    pub fn named_by(&self, column: usize, visit: impl FnMut(EntityId, usize, DefId)) {
        self.named_where(|index| index == column, visit);
    }

    fn named_where(&self, columns: impl Fn(usize) -> bool, mut visit: impl FnMut(EntityId, usize, DefId)) {
        let schema = self.schema();
        let mut listing = Needs::listing(schema, Vec::new());
        for n in schema.needs().iter().filter(|n| columns(n.index)) {
            (n.each)(self, &mut listing, &mut |entity, names| {
                for (table, id) in names.frontier.drain(..) {
                    visit(entity, table, id);
                }
            });
        }
    }

    /// What `seed` adds, followed through the definitions this world holds to everything they
    /// name in turn ([`Def::needs`]), each visited once: `wanted` is all of it. A definition
    /// reached that the world does not hold is, with `library`, read from its table's library
    /// and followed (among `incoming`, or `missing` if the library has nothing for it now);
    /// without, it is among `missing` and what its row would name is not followed (`incoming` is
    /// empty). For what reads a world without curating it: a client ranking what its view needs
    /// by [`World::named`], and what it is about to need that the world does not hold yet.
    pub fn closure_of(&self, seed: impl FnOnce(&mut Needs), library: bool) -> Needed {
        let mut needs = Needs::new(self.schema());
        seed(&mut needs);
        self.followed(needs, library)
    }

    /// `needs` followed to everything it names in turn, through the definitions this world holds,
    /// and through its tables' libraries for those it does not if `library`.
    fn followed(&self, needs: Needs, library: bool) -> Needed {
        let schema = needs.schema;
        let set = self.table_set();
        follow(
            needs,
            |table, id, needs| {
                let keyed = schema.tables()[table].definitions.as_ref().expect("only keyed tables are needed");
                set.as_ref().is_some_and(|set| (keyed.held_needs)(&set.tables[table], id, needs))
            },
            library,
        )
    }

    /// Put in every definition this world needs and does not hold, at once, from its tables'
    /// libraries: what builds a world's tick 0 calls once its state is in. Returns those needed
    /// that no library has, each as its table's name and its id.
    pub fn fill_definitions(&mut self) -> Vec<(&'static str, DefId)> {
        self.fill_definitions_with(|_| {})
    }

    /// [`World::fill_definitions`], with what `extra` adds: what a tool that puts something from the
    /// game's data in a world (a monster of a kind it names) brings in first.
    pub fn fill_definitions_with(&mut self, extra: impl FnOnce(&mut Needs)) -> Vec<(&'static str, DefId)> {
        let needed = self.needed(extra);
        put(self, needed.incoming).expect("a library's definitions go in");
        let schema = self.schema().clone();
        needed.missing.into_iter().map(|(table, id)| (schema.tables()[table].name, id)).collect()
    }
}

impl Schema {
    /// Definition `id` of the keyed table at `table` (the schema's order) and every definition it
    /// names in turn ([`Def::needs`]), each followed once, all from the tables' libraries: what a
    /// world holding it must hold too, whatever else it holds. It is among `wanted` and, if its
    /// library has it, `incoming`; `missing` names whatever no library has. Panics if the table is
    /// not keyed.
    pub fn needed_by(&self, table: usize, id: DefId) -> Needed {
        let info = &self.tables()[table];
        assert!(info.definitions.is_some(), "table `{}` is not keyed", info.name);
        let mut needs = Needs::new(self);
        needs.add_at(table, id);
        follow(needs, |_, _, _| false, true)
    }
}

/// Follow every definition `needs` wants to what it names, until nothing new turns up: from the
/// world if `held` finds it there (adding what it names), else from its table's library if
/// `library` (else it is missing).
fn follow(mut needs: Needs, held: impl Fn(usize, DefId, &mut Needs) -> bool, library: bool) -> Needed {
    let schema = needs.schema;
    let mut incoming = Vec::new();
    let mut missing = Vec::new();
    while let Some((table, id)) = needs.frontier.pop() {
        if held(table, id, &mut needs) {
            continue;
        }
        let keyed = schema.tables()[table].definitions.as_ref().expect("only keyed tables are needed");
        match library.then(|| (keyed.library)(id)).flatten() {
            Some(draft) => {
                (keyed.row_needs)(&draft.row, id, &mut needs);
                incoming.push((table, id, draft));
            }
            None => missing.push((table, id)),
        }
    }
    incoming.sort_by_key(|(table, id, _)| (*table, *id));
    missing.sort();
    Needed { wanted: needs.wanted, incoming, missing }
}

/// Put drafts from the game's data (each with its table) in a world, table by table.
fn put(world: &mut World, drafts: Vec<(usize, DefId, RawDraft)>) -> Result<(), String> {
    let schema = world.schema().clone();
    let mut by_table: BTreeMap<usize, Vec<RawDraft>> = BTreeMap::new();
    for (table, _, draft) in drafts {
        by_table.entry(table).or_default().push(draft);
    }
    for (table, drafts) in by_table {
        let keyed = schema.tables()[table].definitions.as_ref().expect("only keyed tables are needed");
        (keyed.put)(world, drafts)?;
    }
    Ok(())
}

/// The name of the op a [`Curator`] makes, which the kernel applies itself (a game's tools never
/// see it): `{"put": [{"table", "key", "row", "source"}…], "remove": [{"table", "key"}…]}`, a row
/// as the hex of its bytes.
pub const OP: &str = "kernel.definitions";

/// Keeps one world's definitions to what it needs, between ticks ([module docs](self)). A driver
/// holds one per world it steps and asks it for the op of every tick ([`Curator::op`]). What it
/// keeps (when each definition went unneeded, and what the world's columns named when it last
/// read them) is only the driver's: the op it makes is what is recorded.
///
/// **What a tick costs.** What a world needs follows from three things alone: the definitions its
/// components name, those its tables hold, and the libraries. So the curator keeps, for every
/// column that names definitions, what it named when its stamp (`World::column_stamp`) was what
/// it is, and each tick reads again only the columns written since (a battle writes its monsters
/// every tick; what kinds they are stays the same). The closure is followed again, and the held
/// definitions looked through, only when the set of everything named came out different, the
/// world's tables changed, someone arrives, or the last op is still to show in the world. Every
/// other tick costs a stamp for each such column and a reading of the few that were written:
/// exactly the op the whole walk would have made, which is none.
#[derive(Debug)]
pub struct Curator {
    grace: u64,
    /// The held definitions from the game's data the world stopped needing, with the tick it did.
    unneeded: BTreeMap<(usize, DefId), (Box<str>, u64)>,
    /// What each column that names definitions named when last read (the schema's
    /// [`needs`](Schema::needs), in their order), and its stamp then.
    named: Vec<Named>,
    /// Everything those columns name together, each once, in order: what the last walk began from.
    roots: Vec<(usize, DefId)>,
    /// The tables' root the last walk saw.
    tables: Option<crate::content::ContentHash>,
    /// Whether the world was walked at all yet.
    walked: bool,
    /// Whether the last walk had arrivals or definitions to put in, or a definition was taken
    /// away since: what it worked out may not hold once the world moves on, so the next call that
    /// finds any of those columns written walks again.
    unsettled: bool,
    /// A list to read a column's names into, kept for the next.
    spare: Vec<(usize, DefId)>,
}

/// What one column named ([`Curator::named`]).
#[derive(Debug, Default)]
struct Named {
    stamp: u64,
    /// Every definition its components named, each with its table, in the order named.
    ids: Vec<(usize, DefId)>,
}

impl Curator {
    /// A curator that takes a definition away once it has gone unneeded for `grace` ticks.
    pub fn new(grace: u64) -> Curator {
        Curator {
            grace,
            unneeded: BTreeMap::new(),
            named: Vec::new(),
            roots: Vec::new(),
            tables: None,
            walked: false,
            unsettled: false,
            spare: Vec::new(),
        }
    }

    /// Read again what the columns written since the last call name. Returns whether any was
    /// written, and whether everything they name together ([`Curator::roots`]) changed.
    fn read(&mut self, world: &World, schema: &Schema) -> (bool, bool) {
        let needs = schema.needs();
        if self.named.len() != needs.len() {
            self.named.clear();
            self.named.resize_with(needs.len(), Named::default);
            self.walked = false;
        }
        let (mut written, mut renamed) = (false, !self.walked);
        for (n, named) in needs.iter().zip(&mut self.named) {
            let stamp = world.column_stamp(n.index);
            if self.walked && stamp == named.stamp {
                continue;
            }
            written = true;
            named.stamp = stamp;
            let mut listing = Needs::listing(schema, std::mem::take(&mut self.spare));
            (n.walk)(world, &mut listing);
            let mut ids = listing.frontier;
            if ids != named.ids {
                std::mem::swap(&mut ids, &mut named.ids);
                renamed = true;
            }
            ids.clear();
            self.spare = ids;
        }
        if !renamed {
            return (written, false);
        }
        // Columns name the same definitions over and over, and in another order as entities come
        // and go: only the set of them says what the world needs.
        let mut roots = std::mem::take(&mut self.spare);
        for named in &self.named {
            roots.extend_from_slice(&named.ids);
        }
        roots.sort_unstable();
        roots.dedup();
        let changed = roots != self.roots;
        if changed {
            std::mem::swap(&mut roots, &mut self.roots);
        }
        roots.clear();
        self.spare = roots;
        (written, changed)
    }

    /// The op that brings `world`'s definitions to what it needs before its next tick, with
    /// `arrivals` (the records of the identities joining in it) joining it: every definition it
    /// needs and does not hold put in, and those it held from the game's data and has not needed
    /// for the grace taken away. `None` if nothing changes. A world that names the same
    /// definitions and holds the same tables as when it was last walked is not walked again
    /// (see the type's docs).
    pub fn op(&mut self, world: &World, arrivals: &[&Record]) -> Option<Op> {
        let now = world.tick();
        let schema = world.schema();
        if schema.tables().iter().all(|t| t.definitions.is_none()) {
            return None;
        }
        let (written, renamed) = self.read(world, schema);
        let tables = world.tables_root();
        let mut put = Vec::new();
        if !self.walked || renamed || !arrivals.is_empty() || tables != self.tables || (self.unsettled && written) {
            self.walked = true;
            self.tables = tables;
            let mut needs = Needs::new(schema);
            for &(table, id) in &self.roots {
                needs.add_at(table, id);
            }
            for record in arrivals {
                for f in schema.arrival_needs() {
                    f(record, &mut needs);
                }
            }
            let needed = world.followed(needs, true);
            put = needed.incoming;
            let set = world.table_set();
            let mut still = BTreeMap::new();
            for (table, info) in schema.tables().iter().enumerate() {
                let (Some(keyed), Some(set)) = (&info.definitions, &set) else { continue };
                for (id, key, provenance) in (keyed.held)(&set.tables[table]) {
                    if provenance == Provenance::Data && !needed.wanted[table].contains(&id) {
                        let since = self.unneeded.get(&(table, id)).map_or(now, |(_, since)| *since);
                        still.insert((table, id), (key, since));
                    }
                }
            }
            self.unneeded = still;
            self.unsettled = !arrivals.is_empty() || !put.is_empty();
        }
        if self.unneeded.is_empty() && put.is_empty() {
            return None;
        }
        let gone: Vec<(usize, DefId, Box<str>)> = self
            .unneeded
            .iter()
            .filter(|(_, (_, since))| now >= since.saturating_add(self.grace))
            .map(|(&(table, id), (key, _))| (table, id, key.clone()))
            .collect();
        for (table, id, _) in &gone {
            self.unneeded.remove(&(*table, *id));
        }
        if put.is_empty() && gone.is_empty() {
            return None;
        }
        self.unsettled |= !gone.is_empty();
        let name = |table: usize| schema.tables()[table].name;
        let put: Vec<Value> = put
            .into_iter()
            .map(|(table, _, d)| json!({ "table": name(table), "key": d.key, "row": hex(&d.row), "source": d.source }))
            .collect();
        let remove: Vec<Value> = gone.into_iter().map(|(table, _, key)| json!({ "table": name(table), "key": &*key })).collect();
        Some(Op::new(OP, &json!({ "put": put, "remove": remove }), None))
    }
}

/// Apply an [`OP`]: put its definitions in and take its others away. Refused, changing nothing, if
/// it is malformed or names a table that is not keyed.
pub(crate) fn apply(world: &mut World, args: &str) -> Result<Value, String> {
    let args: Value = serde_json::from_str(args).map_err(|e| format!("`{OP}`: arguments are not JSON: {e}"))?;
    let schema = world.schema().clone();
    let table = |entry: &Value| -> Result<usize, String> {
        let name = entry["table"].as_str().ok_or_else(|| format!("`{OP}`: an entry names no table"))?;
        let index = schema.table_index_of_name(name).ok_or_else(|| format!("`{OP}`: no table `{name}`"))?;
        match schema.tables()[index].definitions {
            Some(_) => Ok(index),
            None => Err(format!("`{OP}`: `{name}` is not keyed")),
        }
    };
    let text = |entry: &Value, field: &str| -> Result<String, String> {
        entry[field].as_str().map(str::to_string).ok_or_else(|| format!("`{OP}`: an entry has no `{field}`"))
    };
    let mut put = Vec::new();
    for entry in args["put"].as_array().into_iter().flatten() {
        let row = unhex(&text(entry, "row")?).ok_or_else(|| format!("`{OP}`: a row is not hex"))?;
        let key = text(entry, "key")?;
        put.push((table(entry)?, DefId::of(&key), RawDraft { key, row, source: text(entry, "source")? }));
    }
    let mut remove: BTreeMap<usize, Vec<DefId>> = BTreeMap::new();
    for entry in args["remove"].as_array().into_iter().flatten() {
        remove.entry(table(entry)?).or_default().push(DefId::of(&text(entry, "key")?));
    }
    let report = json!({ "put": put.len(), "removed": remove.values().map(Vec::len).sum::<usize>() });
    let before = world.tables_root();
    if let Err(e) = put_then_remove(world, put, remove) {
        if let Some(root) = before {
            world.insert_resource(Tables { root });
        }
        return Err(e);
    }
    Ok(report)
}

fn put_then_remove(world: &mut World, drafts: Vec<(usize, DefId, RawDraft)>, remove: BTreeMap<usize, Vec<DefId>>) -> Result<(), String> {
    put(world, drafts)?;
    let schema = world.schema().clone();
    for (table, ids) in remove {
        let keyed = schema.tables()[table].definitions.as_ref().expect("checked keyed");
        (keyed.remove)(world, &ids);
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect()
}
