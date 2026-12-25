use std::any::TypeId;
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

use bytemuck::Pod;
use integra_math::hash::{Fnv64, fnv64};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::ask::{Answered, Ask, AskInfo, Asker};
use crate::closure::Needs;
use crate::edge::{Edge, EdgeInfo};
use crate::column::{AnyColumn, Column};
use crate::id::EntityId;
use crate::input::Record;
use crate::mail::{Lap, Letter, LetterInfo, Mirror, Patient, Prompt};
use crate::world::World;
use crate::random::Random;
use crate::signal::{Signal, SignalInfo};
use crate::def::{Def, Library};
use crate::table::{TableInfo, Tables};
use crate::view::View;
use crate::hosting::{BuildInstance, Instance, Restore};

/// A piece of simulation state.
///
/// Components are plain data: fixed layout, no pointers, no padding (`Pod` checks this at compile
/// time). That is what lets a world be snapshotted by copying bytes and forked by cloning
/// columns. Variable-size or shared data belongs in other entities referenced by [`EntityId`],
/// not in a `Vec` or `Box` inside a component.
///
/// [`EntityId`]: crate::EntityId
pub trait Component: Pod + Serialize + DeserializeOwned + Send + Sync + 'static {
    /// The stable schema name, namespaced by the game (`"game.Body"`). Snapshots, logs and agent
    /// queries refer to a component by this name, never by its Rust type.
    const NAME: &'static str;
    /// Bump when the layout or meaning changes; a snapshot with another version is refused
    /// rather than misread.
    const VERSION: u32 = 1;
}

/// What the schema knows about one registered component.
pub struct ComponentInfo {
    pub(crate) type_id: TypeId,
    pub name: &'static str,
    pub version: u32,
    pub size: usize,
    /// To whom it is sent ([`View`]), as it was registered.
    pub view: View,
    /// An all-zero value of the component as JSON: its field names, for agents and tools.
    pub(crate) zero_json: fn() -> serde_json::Value,
    pub(crate) new_column: fn() -> Box<dyn AnyColumn>,
}

/// The set of component types a world can hold, in a fixed order.
///
/// The order is part of the world's identity: it decides snapshot layout and hash, and its
/// [`fingerprint`](Schema::fingerprint) is checked whenever a snapshot crosses a process
/// boundary (disk, network), so two builds with different schemas never silently mix.
pub struct Schema {
    components: Vec<ComponentInfo>,
    /// Where each component type is: a direct-mapped table first (one slot per type hash, the
    /// type compared in full, so a hit is exact), the map for types that collided in it.
    slots: Box<[Option<(TypeId, usize)>]>,
    by_type: HashMap<TypeId, usize, TypeIds>,
    by_name: BTreeMap<&'static str, usize>,
    fingerprint: u64,
    /// Definition tables ([`crate::table`]), in registration order...
    tables: Vec<TableInfo>,
    /// ...and where each table's type is among them: what every read of a table or a setting asks.
    tables_by_type: HashMap<TypeId, usize, TypeIds>,
    tables_fingerprint: u64,
    /// Signal kinds ([`crate::signal`]), in registration order.
    signals: Vec<SignalInfo>,
    /// Edges ([`crate::edge`]), in registration order.
    edges: Vec<EdgeInfo>,
    /// What components name ([`crate::closure`]), in registration order.
    needs: Vec<ComponentNeeds>,
    /// What records name ([`crate::closure`]), in registration order.
    arrival_needs: Vec<fn(&Record, &mut Needs)>,
    /// Kinds of letter ([`crate::mail`]), in registration order.
    letters: Vec<LetterInfo>,
    /// Kinds of ask ([`crate::ask`]), in registration order, and whom one is carried out for.
    asks: Vec<AskInfo>,
    asker: Option<Asker>,
    /// What features do to a world loaded from storage ([`crate::hosting::restore`]), each by its
    /// name, in registration order.
    restores: Vec<(&'static str, Restore)>,
    /// How features build instances ([`Schema::instance`]), in registration order.
    instances: Vec<BuildInstance>,
}

/// The slot of a type in [`Schema`]'s direct-mapped table of `len` (a power of two) slots.
#[inline]
fn slot(type_id: TypeId, len: usize) -> usize {
    use std::hash::Hash;
    let mut hasher = TypeIdHasher::default();
    type_id.hash(&mut hasher);
    hasher.finish() as usize & (len - 1)
}

impl Schema {
    pub fn builder() -> SchemaBuilder {
        SchemaBuilder::default().component::<Random>(View::Always)
    }

    pub fn components(&self) -> &[ComponentInfo] {
        &self.components
    }

    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    /// Where component `T` is in this schema: what every typed access to a world starts with.
    #[inline]
    pub fn index_of<T: Component>(&self) -> usize {
        let type_id = TypeId::of::<T>();
        if let Some((t, index)) = self.slots[slot(type_id, self.slots.len())]
            && t == type_id
        {
            return index;
        }
        match self.by_type.get(&type_id) {
            Some(&index) => index,
            None => panic!("component `{}` is not in this world's schema", T::NAME),
        }
    }

    /// Where the component of the type `type_id` is, if it is in this schema.
    pub(crate) fn place_of(&self, type_id: TypeId) -> Option<usize> {
        self.by_type.get(&type_id).copied()
    }

    pub fn index_of_name(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    /// The definition tables a world of this schema holds ([`crate::table`]), in order.
    pub fn tables(&self) -> &[TableInfo] {
        &self.tables
    }

    /// A hash of the tables' names, versions and row sizes, in order: what a world's root node of
    /// tables is made for.
    pub fn tables_fingerprint(&self) -> u64 {
        self.tables_fingerprint
    }

    /// Where table `T` is among [`Schema::tables`].
    pub fn table_index<T: Component>(&self) -> usize {
        self.table_index_of(TypeId::of::<T>(), T::NAME)
    }

    /// Where the table of the type `type_id` (called `name`) is among [`Schema::tables`].
    pub(crate) fn table_index_of(&self, type_id: TypeId, name: &str) -> usize {
        match self.tables_by_type.get(&type_id) {
            Some(&index) => index,
            None => panic!("table `{name}` is not in this world's schema"),
        }
    }

    pub fn table_index_of_name(&self, name: &str) -> Option<usize> {
        self.tables.iter().position(|t| t.name == name)
    }

    /// What components name, each with where it is ([`crate::closure`]).
    pub(crate) fn needs(&self) -> &[ComponentNeeds] {
        &self.needs
    }

    /// Where each component (or resource) that names definitions is ([`Rules::needs`]), in the
    /// order they were registered (one named by two features, twice): the columns whose
    /// [stamps](World::column_stamp) say whether what a world names may have changed.
    ///
    /// [`Rules::needs`]: crate::Rules::needs
    pub fn naming(&self) -> impl ExactSizeIterator<Item = usize> + '_ {
        self.needs.iter().map(|n| n.index)
    }

    /// What records name ([`crate::closure`]).
    pub(crate) fn arrival_needs(&self) -> &[fn(&Record, &mut Needs)] {
        &self.arrival_needs
    }

    /// The signal kinds a world of this schema emits ([`crate::signal`]), in order.
    pub fn signals(&self) -> &[SignalInfo] {
        &self.signals
    }

    /// The edges whose signals a step of this schema emits ([`crate::edge`]), in order.
    pub fn edges(&self) -> &[EdgeInfo] {
        &self.edges
    }

    /// The kinds of letter a world of this schema posts ([`crate::mail`]), in order.
    pub fn letters(&self) -> &[LetterInfo] {
        &self.letters
    }

    /// The kinds of ask actors may make of a world of this schema ([`crate::ask`]), in order.
    pub fn asks(&self) -> &[AskInfo] {
        &self.asks
    }

    /// Whom an actor's asks are carried out for ([`SchemaBuilder::askers`]).
    pub(crate) fn asker(&self) -> Option<Asker> {
        self.asker
    }

    /// A JSON description of every kind of ask: its name, its version and what it may say (its
    /// variants, or its fields).
    pub fn describe_asks(&self) -> serde_json::Value {
        serde_json::Value::Array(
            self.asks.iter().map(|a| serde_json::json!({ "name": a.name, "version": a.version, "says": a.says })).collect(),
        )
    }

    /// What the features of this schema do to a world loaded from storage, each by its name, in
    /// order ([`SchemaBuilder::restored`]).
    pub fn restores(&self) -> &[(&'static str, Restore)] {
        &self.restores
    }

    /// The instance named `name` the first of this schema's features that builds one by that
    /// name builds ([`SchemaBuilder::instance`]), in order; none if none does.
    pub fn instance(&self, name: &str) -> Option<Instance> {
        self.instances.iter().find_map(|build| build(name))
    }

    /// Where signal kind `T` is among [`Schema::signals`].
    pub fn signal_index<T: Signal>(&self) -> usize {
        let type_id = TypeId::of::<T>();
        match self.signals.iter().position(|s| s.type_id == type_id) {
            Some(index) => index,
            None => panic!("signal `{}` is not in this world's schema", T::NAME),
        }
    }

    pub fn signal_index_of_name(&self, name: &str) -> Option<usize> {
        self.signals.iter().position(|s| s.name == name)
    }

    /// A JSON description of every table: name, version, row size and an all-zero row.
    pub fn describe_tables(&self) -> serde_json::Value {
        serde_json::Value::Array(
            self.tables
                .iter()
                .map(|t| serde_json::json!({ "name": t.name, "version": t.version, "size": t.size, "keyed": t.keyed, "setting": t.setting, "example": (t.zero_json)() }))
                .collect(),
        )
    }

    /// A JSON description of every component: name, version, byte size and an all-zero example.
    pub fn describe(&self) -> serde_json::Value {
        serde_json::Value::Array(
            self.components
                .iter()
                .map(|c| {
                    serde_json::json!({
                        "name": c.name,
                        "version": c.version,
                        "size": c.size,
                        "view": c.view.name(),
                        "example": (c.zero_json)(),
                    })
                })
                .collect(),
        )
    }
}

/// Hashes a [`TypeId`] by taking it as it comes: it is already a hash (and `TypeId` feeds its
/// hasher one `u64`), so the lookup every component access makes costs a probe, not a SipHash.
type TypeIds = BuildHasherDefault<TypeIdHasher>;

#[derive(Default)]
pub(crate) struct TypeIdHasher(u64);

impl Hasher for TypeIdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write_u64(&mut self, n: u64) {
        self.0 ^= n;
    }

    fn write(&mut self, bytes: &[u8]) {
        // Not how `TypeId` hashes today; kept correct should that change.
        self.0 ^= fnv64(bytes);
    }
}

#[derive(Default)]
pub struct SchemaBuilder {
    components: Vec<ComponentInfo>,
    by_type: HashMap<TypeId, usize, TypeIds>,
    by_name: BTreeMap<&'static str, usize>,
    tables: Vec<TableInfo>,
    signals: Vec<SignalInfo>,
    edges: Vec<(EdgeInfo, &'static str)>,
    needs: Vec<ComponentNeeds>,
    arrival_needs: Vec<fn(&Record, &mut Needs)>,
    letters: Vec<LetterInfo>,
    asks: Vec<AskInfo>,
    asker: Option<Asker>,
    restores: Vec<(&'static str, Restore)>,
    instances: Vec<BuildInstance>,
}

/// What one component names ([`SchemaBuilder::needs`]).
pub(crate) struct ComponentNeeds {
    pub(crate) name: &'static str,
    /// Where the component is in the schema.
    pub(crate) index: usize,
    /// Every definition the world's components of it name.
    pub(crate) walk: Walk,
    /// The same, entity by entity ([`World::named`]).
    pub(crate) each: Each,
}

/// What walks a world's components of one type for what they name.
pub(crate) type Walk = Box<dyn Fn(&World, &mut Needs) + Send + Sync>;

/// What walks a world's components of one type for what each names: it adds what one entity's
/// component names to the needs it is given, then hands them to `visit` with that entity, one
/// entity after another in id order.
pub(crate) type Each = Box<dyn Fn(&World, &mut Needs, &mut dyn FnMut(EntityId, &mut Needs)) + Send + Sync>;

impl SchemaBuilder {
    /// Component `T`, sent as `view` says ([`crate::view`]).
    pub fn component<T: Component>(mut self, view: View) -> Self {
        assert!(size_of::<T>() > 0, "component `{}` is zero-sized; give markers a u8 field", T::NAME);
        assert!(!self.by_name.contains_key(T::NAME), "component name `{}` is registered twice", T::NAME);
        let index = self.components.len();
        self.components.push(ComponentInfo {
            type_id: TypeId::of::<T>(),
            name: T::NAME,
            version: T::VERSION,
            size: size_of::<T>(),
            view,
            zero_json: || serde_json::to_value(T::zeroed()).unwrap_or(serde_json::Value::Null),
            new_column: || Box::new(Column::<T>::default()),
        });
        self.by_type.insert(TypeId::of::<T>(), index);
        self.by_name.insert(T::NAME, index);
        self
    }

    /// A definition table ([`crate::table`]): rows of `T` the world names as content instead of
    /// holding them in a column. A schema with tables also holds the [`Tables`] resource.
    pub fn table<T: Component>(mut self) -> Self {
        assert!(size_of::<T>() > 0, "table `{}` has zero-sized rows", T::NAME);
        assert!(
            !self.by_name.contains_key(T::NAME) && self.tables.iter().all(|t| t.name != T::NAME),
            "table name `{}` is registered twice",
            T::NAME
        );
        self.tables.push(TableInfo::of::<T>());
        self
    }

    /// A keyed definition table ([`crate::def`]): definitions of `T`, each its own content node
    /// named by a stable id, held as a table the world names, given from `library` when a world
    /// needs one it does not hold ([`crate::closure`]). A schema with tables also holds the
    /// [`Tables`] resource.
    pub fn definitions<T: Def>(mut self, library: Library<T>) -> Self {
        assert!(size_of::<T>() > 0, "table `{}` has zero-sized rows", T::NAME);
        assert!(
            !self.by_name.contains_key(T::NAME) && self.tables.iter().all(|t| t.name != T::NAME),
            "table name `{}` is registered twice",
            T::NAME
        );
        self.tables.push(TableInfo::keyed::<T>(library));
        self
    }

    /// A setting ([`crate::setting`]): what a world plays by, held as a table of one document. A
    /// schema with tables also holds the [`Tables`] resource.
    pub fn setting<T: crate::setting::Setting + PartialEq>(mut self) -> Self {
        assert!(
            !self.by_name.contains_key(T::NAME) && self.tables.iter().all(|t| t.name != T::NAME),
            "table name `{}` is registered twice",
            T::NAME
        );
        self.tables.push(TableInfo::setting::<T>());
        self
    }

    /// What component (or resource) `T` names ([`crate::closure`]): definitions a world holding
    /// one must hold too. `T` may be registered before or after this, by any feature.
    pub fn needs<T: Component>(mut self, needs: fn(&T, &mut Needs)) -> Self {
        self.needs.push(ComponentNeeds {
            name: T::NAME,
            index: usize::MAX,
            walk: Box::new(move |world, out| {
                for (_, c) in world.iter::<T>() {
                    needs(c, out);
                }
            }),
            each: Box::new(move |world, out, visit| {
                for (entity, c) in world.iter::<T>() {
                    needs(c, out);
                    visit(entity, out);
                }
            }),
        });
        self
    }

    /// What an identity's [`Record`] names ([`crate::closure`]): the definitions a world must hold
    /// when it joins with it (what the rules give it from its record), ahead of the join.
    pub fn arrival_needs(mut self, needs: fn(&Record, &mut Needs)) -> Self {
        self.arrival_needs.push(needs);
        self
    }

    /// A signal kind ([`crate::signal`]): what the rules emit of a tick, never state.
    pub fn signal<T: Signal>(mut self) -> Self {
        assert!(size_of::<T>() > 0, "signal `{}` is zero-sized; give markers a u8 field", T::NAME);
        assert!(self.signals.iter().all(|s| s.name != T::NAME), "signal name `{}` is registered twice", T::NAME);
        assert!(self.signals.len() < u16::MAX as usize, "too many signal kinds");
        self.signals.push(SignalInfo::of::<T>());
        self
    }

    /// A kind of letter ([`crate::mail`]): what it says as it goes. Its bytes ride in the outbox's
    /// lanes ([`Prompt`], [`Patient`], never sent to a client), which a schema with letters holds.
    pub fn letter<L: Letter>(mut self) -> Self {
        let info = LetterInfo::of::<L>();
        assert!(
            self.letters.iter().all(|l| l.channel != info.channel),
            "letter `{}` is registered twice (or its name hashes as another's)",
            L::NAME
        );
        self.letters.push(info);
        self
    }

    /// A mirrored table ([`crate::mail::mirror`]): its pages, a kind of letter of their own, and the
    /// laps owed of it ([`Lap`], never sent to a client), which a schema with a mirror holds.
    pub fn mirror<M: Mirror>(mut self) -> Self {
        let info = LetterInfo::page::<M>();
        assert!(
            self.letters.iter().all(|l| l.channel != info.channel),
            "mirror `{}` is registered twice (or its name hashes as another letter's)",
            M::NAME
        );
        self.letters.push(info);
        self
    }

    /// A kind of ask ([`crate::ask`]): what an actor may ask of the rules once. A schema with asks
    /// also has the signal that answers them ([`Answered`]), and says who asks
    /// ([`SchemaBuilder::askers`]).
    pub fn ask<T: Ask>(mut self) -> Self {
        let info = AskInfo::of::<T>();
        assert!(
            self.asks.iter().all(|a| a.kind != info.kind),
            "ask `{}` is registered twice (or its name hashes as another's)",
            T::NAME
        );
        if self.asks.is_empty() {
            self = self.signal::<Answered>();
        }
        self.asks.push(info);
        self
    }

    /// Whom an actor's asks are carried out for: the entity it plays, or none while none may be
    /// (it plays nobody, the world is held still).
    pub fn askers(mut self, asker: Asker) -> Self {
        assert!(self.asker.is_none(), "who asks is said twice");
        self.asker = Some(asker);
        self
    }

    /// An edge ([`crate::edge`]): what the rules emit when a component of `E::Of` changes over a
    /// step. Its component must be registered too (before or after).
    pub fn edge<E: Edge>(mut self) -> Self {
        self.edges.push((EdgeInfo::of::<E>(), <E::Of as Component>::NAME));
        self
    }

    /// What a feature does to a world loaded from storage ([`crate::hosting::restore`]), under a
    /// name of its own (what an operator's log says it did by).
    pub fn restored(mut self, name: &'static str, run: Restore) -> Self {
        assert!(self.restores.iter().all(|(n, _)| *n != name), "restore `{name}` is registered twice");
        self.restores.push((name, run));
        self
    }

    /// How a feature builds the instances named its way ([`Schema::instance`]).
    pub fn instance(mut self, build: BuildInstance) -> Self {
        self.instances.push(build);
        self
    }

    pub fn build(mut self) -> Schema {
        if !self.tables.is_empty() {
            self = self.component::<Tables>(View::Always);
        }
        if !self.letters.is_empty() {
            self = self.component::<Prompt>(View::Never).component::<Patient>(View::Never);
        }
        if self.letters.iter().any(LetterInfo::is_page) {
            self = self.component::<Lap>(View::Never);
        }
        let mut hash = Fnv64::new();
        for c in &self.components {
            hash.write(c.name.as_bytes());
            hash.write(&(if crate::fault!("kernel.fingerprint_skips_version") { 0 } else { c.version }).to_le_bytes());
            hash.write(&(c.size as u64).to_le_bytes());
        }
        let mut tables = Fnv64::new();
        for t in &self.tables {
            tables.write(match (t.keyed, t.setting) {
                (true, _) => b"keyed ",
                (_, true) => b"setting ",
                _ => b"dense ",
            });
            tables.write(t.name.as_bytes());
            tables.write(&t.version.to_le_bytes());
            tables.write(&(t.size as u64).to_le_bytes());
        }
        let tables_fingerprint = tables.finish();
        hash.write(&tables_fingerprint.to_le_bytes());
        for s in &self.signals {
            hash.write(b"signal");
            hash.write(s.name.as_bytes());
            hash.write(&s.version.to_le_bytes());
            hash.write(&(s.size as u64).to_le_bytes());
        }
        for l in &self.letters {
            hash.write(b"letter");
            hash.write(l.name.as_bytes());
            hash.write(&(l.size as u64).to_le_bytes());
        }
        for a in &self.asks {
            a.fingerprint(&mut hash);
        }
        assert!(
            self.asks.is_empty() || self.asker.is_some(),
            "asks are registered, but not whom one is carried out for (`askers`)"
        );
        for (edge, component) in &self.edges {
            assert!(
                self.by_name.contains_key(component),
                "edge `{}` reads `{component}`, which no one registers",
                edge.name
            );
        }
        for n in &mut self.needs {
            n.index = *self
                .by_name
                .get(n.name)
                .unwrap_or_else(|| panic!("what `{}` needs is registered, but no component `{}` is", n.name, n.name));
        }
        let mut slots = vec![None; (self.components.len() * 4).next_power_of_two()].into_boxed_slice();
        let len = slots.len();
        for (&type_id, &index) in &self.by_type {
            let at = &mut slots[slot(type_id, len)];
            if at.is_none() {
                *at = Some((type_id, index));
            }
        }
        Schema {
            components: self.components,
            slots,
            by_type: self.by_type,
            by_name: self.by_name,
            fingerprint: hash.finish(),
            tables_by_type: self.tables.iter().enumerate().map(|(i, t)| (t.type_id, i)).collect(),
            tables: self.tables,
            tables_fingerprint,
            signals: self.signals,
            edges: self.edges.into_iter().map(|(edge, _)| edge).collect(),
            needs: self.needs,
            arrival_needs: self.arrival_needs,
            letters: self.letters,
            asks: self.asks,
            asker: self.asker,
            restores: self.restores,
            instances: self.instances,
        }
    }
}
