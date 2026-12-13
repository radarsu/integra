//! **The presentation closure**: which of the game's heavy assets (models, animation clips,
//! sounds, textures, icons: whatever the game names by its asset key `K`) a client holds, worked
//! out from the world it draws and ranked by how soon each is needed.
//!
//! This is the client's mirror of `integra_kernel::closure`. The rules hold what the partition
//! needs: every definition its state names, followed through what definitions name in turn. The
//! client holds what its view needs, by how soon: the assets of those same definitions, the
//! nearest first. One graph, declared once, answers both, so a new piece of content is drawn and
//! heard because it is named, not because some feature remembered to watch for it.
//!
//! - **Definitions name assets** ([`Graph::on`]): beside a keyed table, the game says which
//!   assets one definition names, from its key, its row and the text it was written in. The same
//!   function reads a definition a world holds and a draft from the game's files with no world,
//!   and what it says of a definition is kept by the definition's content node (a draft's by the
//!   node it is once a world holds it, `Draft::node`, so the two share it), so its text is read
//!   once per process however often it is asked ([`MEMO`] nodes at most: past that the memo
//!   starts again).
//! - **What a view wants** ([`Graph::wanted`]): every entity's definitions
//!   ([`World::named`](integra_kernel::World::named)) at how soon that entity is needed (the
//!   caller's `near`: on screen, close by, far away), a resource's at [`Need::Soon`], and the
//!   definitions the caller seeds at theirs ([`Wants::def`]: the player's own things now, what the
//!   next place can put in play soon); followed through what definitions name, a definition taking
//!   the soonest need of whatever names it; every other definition the world holds at
//!   [`Need::Later`] (the partition may put it in play any tick); then each definition's assets,
//!   an asset taking the soonest need of the definitions naming it. A definition reached that the
//!   world does not hold (the next place's, before the client travels there) is read from its
//!   table's library, and names nothing while the library has nothing for it. Roots that are no
//!   definition (what is always shown) are added as they are ([`Wants::add`]). A table no one
//!   registered assets for names none.
//! - **Assets that name assets** ([`Graph::further`]): an asset that is a file of its own (an
//!   effect's file, which names the effects it uses and the texture layers it draws from; a
//!   library of sounds, which names its events) names what it names once it is had, and nothing
//!   before: what a view wants is followed through it, each asset it names at the soonest need of
//!   whatever names it, so the second hop is taken as soon as the file has come, at the need of
//!   what named the file.
//! - **What a tool weighs** ([`Graph::of_definition`]): one definition, everything it pulls into
//!   any world that holds it (`Schema::needed_by`), and the assets of each, from the game's files
//!   with no world, followed through what those assets name in turn.
//! - **What a client holds** ([`Curator`]): the wanted set, followed one diff at a time. An asset
//!   is asked when it is first wanted and again when it is wanted sooner than it was asked; it is
//!   let go once it has not been wanted at [`Need::Soon`] or sooner for [`IDLE_MS`] (one wanted
//!   only [`Need::Later`], far away or merely held by the partition, does not keep what was loaded
//!   for it), and one held only at `Later` is let go once nothing wants it at all for as long.
//! - **What a loader keeps of them** ([`Residency`]): each kind of asset a client has lazily (a
//!   file of definitions' sounds, an effect's file, a texture layer, a recording's samples) keeps
//!   one book: how soon each is wanted, whether it was asked for at that need (asked again only
//!   when it is wanted sooner), whether it is in, and what to let go; a device lost forgets what
//!   was in, so what is still wanted is asked for again.
//! - **Work follows change** ([`Curator::due`]): what a view wants follows from the columns that
//!   name definitions, the world's tables, the files that have come and where things are, so it
//!   is worked out again only when what one of those columns names or the tables changed (a
//!   column's stamp moving is only a reason to look: a monster's is written every tick, its kind
//!   seldom), a file of the data's lazy part arrived (`integra_data::arrivals`), or
//!   [`MOVEMENT_MS`] went by (things move).
//! - **Misses** ([`miss`], [`take_misses`]): in a debug build a client notes each asset it used
//!   that the graph never named, so a test can say the graph names everything that is drawn.
//!
//! Nothing here names what the assets are or what the game is: the keys are the game's, the
//! nearness is the game's, and what to do with an asked or released asset is the game's loader's.
//! It reads no clock (the caller says what time it is), so the same world and the same times make
//! the same changes.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::{Debug, Display};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use integra_kernel::content::ContentHash;
use integra_kernel::def::RawDraft;
use integra_kernel::{Def, DefId, Definition, Draft, EntityId, Needed, Schema, World};

pub use crate::loading::Need;

mod residency;
pub use residency::Residency;

/// How long an asset may go without being wanted at [`Need::Soon`] or sooner before it is let go
/// (milliseconds): a minute, as the client lets an idle character's look go, so what walks out of
/// sight and back costs nothing.
pub const IDLE_MS: f64 = 60_000.0;

/// How long what a view wants may stand without being worked out again while nothing it follows
/// from was written (milliseconds): things move, so how near each is changes.
pub const MOVEMENT_MS: f64 = 250.0;

/// The most definitions whose assets a graph keeps at once: past it, the memo starts again (a
/// process meets that many only by retuning content over and over).
pub const MEMO: usize = 16_384;

/// How many distinct misses a thread notes before it notes no more ([`miss`]).
const MAX_MISSES: usize = 256;

/// What one definition of keyed table `T` names among the game's assets: given its key, its row
/// and the text it was written in, push each asset to `out` (in any order, as often as it likes).
/// It must depend on nothing else: what it says is kept by the definition.
pub type Edges<T, K> = fn(key: &str, row: &T, source: &str, out: &mut Vec<K>);

/// What an asset names in turn ([`Graph::further`]): given the asset, push each asset it names to
/// `out`. An asset that is a file of its own (an effect's, which names the effects it uses and the
/// texture layers it draws from) says what it names only once the file is had: until then it
/// names nothing, and once it has come it names what it names. It is asked every time what a view
/// wants is worked out ([`Graph::wanted`]: [`Curator::due`] says when, a file arriving among the
/// times), so it must be cheap: the game keeps what a file says once it has read it.
pub type Further<K> = fn(asset: &K, out: &mut Vec<K>);

/// Which assets the game's definitions name ([module docs](self)): registered per keyed table,
/// asked of a world or of one definition.
pub struct Graph<K> {
    tables: Vec<On<K>>,
    further: Option<Further<K>>,
    memo: Memo<K>,
}

/// One keyed table's assets ([`Graph::on`]), without naming its type.
struct On<K> {
    name: &'static str,
    type_id: TypeId,
    /// Its [`Edges`], as they were given (for a typed ask).
    edges: Box<dyn Any + Send + Sync>,
    held: ReadHeld<K>,
    drafted: ReadDraft<K>,
}

/// What reads every definition of one table a world holds: each with its table, id and assets.
type ReadHeld<K> = Box<dyn Fn(&World, &Memo<K>, &mut dyn FnMut(usize, DefId, &[K])) + Send + Sync>;

/// What reads the assets of a draft of one table from the game's files.
type ReadDraft<K> = Box<dyn Fn(RawDraft, &Memo<K>) -> Arc<[K]> + Send + Sync>;

/// What each definition named, by its node (bounded by [`MEMO`]).
struct Memo<K>(Mutex<HashMap<ContentHash, Arc<[K]>>>);

impl<K: Ord> Memo<K> {
    fn lock(&self) -> MutexGuard<'_, HashMap<ContentHash, Arc<[K]>>> {
        // Nothing is left half written in it: an entry goes in whole or not at all.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The assets of the definition that is `node`, as `edges` says them the first time.
    fn of(&self, node: ContentHash, edges: impl FnOnce(&mut Vec<K>)) -> Arc<[K]> {
        if let Some(assets) = self.lock().get(&node) {
            return assets.clone();
        }
        let mut out = Vec::new();
        edges(&mut out);
        out.sort();
        out.dedup();
        let assets: Arc<[K]> = out.into();
        let mut memo = self.lock();
        if memo.len() >= MEMO {
            memo.clear();
        }
        memo.insert(node, assets.clone());
        assets
    }
}

/// One definition [`Graph::of_definition`] weighs: where it is, and the assets it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pulled<K> {
    /// Its table, in the schema's order.
    pub table: usize,
    pub id: DefId,
    pub key: String,
    /// Its assets and what they name in turn ([`Graph::further`]), sorted, each once (none if
    /// its table has none registered).
    pub assets: Arc<[K]>,
}

/// What a view wants besides what its world's entities name ([`Graph::wanted`]'s `extra`): assets
/// that are no definition's, and definitions it seeds itself (the player's own things, what the
/// next place can put in play), each at the soonest it is needed.
pub struct Wants<'w, K> {
    schema: &'w Schema,
    assets: BTreeMap<K, Need>,
    /// The definitions seeded ([`Wants::def`]), each with its table, at the soonest asked.
    defs: BTreeMap<(usize, DefId), Need>,
}

impl<K: Ord> Wants<'_, K> {
    /// `asset` is wanted at `need` (or sooner, if it already is).
    pub fn add(&mut self, asset: K, need: Need) {
        soonest(&mut self.assets, asset, need);
    }

    /// Every one of `assets` is wanted at `need` (or sooner).
    pub fn all(&mut self, assets: impl IntoIterator<Item = K>, need: Need) {
        for asset in assets {
            self.add(asset, need);
        }
    }

    /// Definition `id` of keyed table `T` is wanted at `need` (or sooner): followed through what
    /// it names and mapped to assets as one an entity names at `need` is, whether the world holds
    /// it or not. One it does not hold is read from its table's library (`def::Library`); while
    /// the library has nothing for it (in a browser, until its file has come), it names nothing.
    /// None is nothing. Panics if `T` is not a table of the world's schema.
    pub fn def<T: Def>(&mut self, id: DefId, need: Need) {
        if !id.is_none() {
            soonest(&mut self.defs, (self.schema.table_index::<T>(), id), need);
        }
    }
}

/// `key` in `map` at `need`, or at the sooner need it is at already.
fn soonest<Q: Ord>(map: &mut BTreeMap<Q, Need>, key: Q, need: Need) {
    let at = map.entry(key).or_insert(need);
    *at = (*at).min(need);
}

impl<K: Ord + Clone + Debug + 'static> Default for Graph<K> {
    fn default() -> Self {
        Graph { tables: Vec::new(), further: None, memo: Memo(Mutex::new(HashMap::new())) }
    }
}

impl<K: Ord + Clone + Debug + 'static> Graph<K> {
    /// A graph that names no assets yet.
    pub fn new() -> Graph<K> {
        Graph::default()
    }

    /// The assets one definition of keyed table `T` names, as `edges` says. Panics if `T`'s are
    /// registered already.
    pub fn on<T: Def>(&mut self, edges: Edges<T, K>) -> &mut Self {
        assert!(
            self.tables.iter().all(|on| on.type_id != TypeId::of::<T>()),
            "the assets of `{}` are registered twice",
            T::NAME
        );
        self.tables.push(On {
            name: T::NAME,
            type_id: TypeId::of::<T>(),
            edges: Box::new(edges),
            held: Box::new(move |world, memo, visit| {
                let table = world.schema().table_index::<T>();
                for (definition, row) in world.defs::<T>().entries() {
                    let assets = memo.of(definition.node, |out| edges(&definition.key, row, definition.source(), out));
                    visit(table, definition.id, &assets);
                }
            }),
            drafted: Box::new(move |raw, memo| {
                let draft = raw.typed::<T>().expect("a library's draft is a row of its table");
                memo.of(draft.node(), |out| edges(&draft.key, &draft.row, &draft.source, out))
            }),
        });
        self
    }

    /// What each asset names in turn, as `further` says ([`Further`]): followed by
    /// [`Graph::wanted`] (an asset at the soonest need of whatever names it) and
    /// [`Graph::of_definition`]. Panics if it is registered already.
    pub fn further(&mut self, further: Further<K>) -> &mut Self {
        assert!(self.further.is_none(), "what assets name in turn is registered twice");
        self.further = Some(further);
        self
    }

    /// `assets` (each at the soonest it is needed) and every asset they name in turn
    /// ([`Graph::further`]), each at the soonest need of whatever names it: what is reached from
    /// those needed now first, then soon, then later, so each is followed once a need.
    fn follow(&self, assets: &mut BTreeMap<K, Need>) {
        let Some(further) = self.further else { return };
        let mut named = Vec::new();
        for need in [Need::Now, Need::Soon, Need::Later] {
            let mut todo: Vec<K> = assets.iter().filter(|&(_, &n)| n == need).map(|(asset, _)| asset.clone()).collect();
            while let Some(asset) = todo.pop() {
                further(&asset, &mut named);
                for next in named.drain(..) {
                    if assets.get(&next).is_none_or(|&was| was > need) {
                        assets.insert(next.clone(), need);
                        todo.push(next);
                    }
                }
            }
        }
    }

    /// `assets` and every asset they name in turn ([`Graph::further`]), sorted, each once.
    fn closure(&self, assets: Arc<[K]>) -> Arc<[K]> {
        if self.further.is_none() {
            return assets;
        }
        let mut all: BTreeMap<K, Need> = assets.iter().map(|asset| (asset.clone(), Need::Now)).collect();
        self.follow(&mut all);
        all.into_keys().collect()
    }

    /// `T`'s edges, if registered.
    fn edges<T: Def>(&self) -> Option<Edges<T, K>> {
        let on = self.tables.iter().find(|on| on.type_id == TypeId::of::<T>())?;
        on.edges.downcast_ref::<Edges<T, K>>().copied()
    }

    /// The assets `definition` (a world's, with its `row`: `Defs::entry`) names, sorted, each
    /// once; none if `T` has none registered.
    pub fn of<T: Def>(&self, definition: &Definition, row: &T) -> Arc<[K]> {
        match self.edges::<T>() {
            Some(edges) => self.memo.of(definition.node, |out| edges(&definition.key, row, definition.source(), out)),
            None => Arc::from(Vec::new()),
        }
    }

    /// The assets `draft` (a tool's, with no world) names, as [`Graph::of`] says them of the
    /// definition it makes.
    pub fn of_draft<T: Def>(&self, draft: &Draft<T>) -> Arc<[K]> {
        match self.edges::<T>() {
            Some(edges) => self.memo.of(draft.node(), |out| edges(&draft.key, &draft.row, &draft.source, out)),
            None => Arc::from(Vec::new()),
        }
    }

    /// Every asset `world` wants, each at the soonest it is needed ([module docs](self)):
    /// - each entity's definitions at `near(entity)` (`near` is never asked of
    ///   [`EntityId::WORLD`]: what a resource names is wanted [`Need::Soon`]), and the
    ///   definitions `extra` seeds ([`Wants::def`]) at theirs;
    /// - what those name in turn, each at the soonest of whatever names it;
    /// - every other definition the world holds at [`Need::Later`];
    /// - each definition's assets ([`Graph::on`]), an asset at the soonest of the definitions
    ///   naming it;
    /// - the assets `extra` adds ([`Wants::add`]: roots that are no definition);
    /// - and what every one of those assets names in turn ([`Graph::further`]: what an effect's
    ///   file names once it has come), each at the soonest need of whatever names it.
    ///
    /// A definition reached that the world does not hold is read from its table's library
    /// (`World::closure_of` with the libraries), and names nothing while the library has nothing
    /// for it; an asset whose file has not come names nothing yet. The library and the further
    /// edges are asked each time this reaches them: [`Curator::due`] says how often.
    pub fn wanted(
        &self,
        world: &World,
        near: &dyn Fn(EntityId) -> Need,
        extra: impl FnOnce(&mut Wants<'_, K>),
    ) -> BTreeMap<K, Need> {
        let schema = world.schema();
        let mut wants = Wants { schema, assets: BTreeMap::new(), defs: BTreeMap::new() };
        extra(&mut wants);
        let Wants { mut assets, defs: mut named, .. } = wants;
        // How soon each entity is needed is asked once per entity, however much it names.
        let mut nearness: HashMap<EntityId, Need> = HashMap::new();
        world.named(|entity, table, id| {
            let need = match entity {
                EntityId::WORLD => Need::Soon,
                _ => *nearness.entry(entity).or_insert_with(|| near(entity)),
            };
            soonest(&mut named, (table, id), need);
        });
        // What the definitions named at each need name in turn, the soonest first: a definition
        // is as soon as the first of these that reaches it; one held that none reaches is later.
        let reached: Vec<(Need, Needed)> = [Need::Now, Need::Soon, Need::Later]
            .into_iter()
            .filter(|&need| named.values().any(|&n| n == need))
            .map(|need| {
                let seeds = named.iter().filter(|&(_, &n)| n == need).map(|(&at, _)| at);
                (need, world.closure_of(|needs| seeds.for_each(|(table, id)| needs.add_at(table, id)), true))
            })
            .collect();
        let need_of = |table: usize, id: DefId| {
            reached.iter().find(|(_, needed)| needed.wanted[table].contains(&id)).map_or(Need::Later, |&(need, _)| need)
        };
        for on in &self.tables {
            (on.held)(world, &self.memo, &mut |table, id, list| {
                let need = need_of(table, id);
                for asset in list {
                    soonest(&mut assets, asset.clone(), need);
                }
            });
        }
        // Those the world does not hold, as their libraries gave them.
        let mut drafted = BTreeSet::new();
        for (need, needed) in reached {
            for (table, id, draft) in needed.incoming {
                let Some(on) = self.on_table(schema, table) else { continue };
                if drafted.insert((table, id)) {
                    for asset in (on.drafted)(draft, &self.memo).iter() {
                        soonest(&mut assets, asset.clone(), need);
                    }
                }
            }
        }
        self.follow(&mut assets);
        assets
    }

    /// The assets registered for the table at `table` in `schema`, if any.
    fn on_table(&self, schema: &Schema, table: usize) -> Option<&On<K>> {
        let name = schema.tables()[table].name;
        self.tables.iter().find(|on| on.name == name)
    }

    /// Definition `id` of the keyed table at `table` (the schema's order) and every definition it
    /// pulls into any world that holds it (`Schema::needed_by`), each with its assets, from the
    /// tables' libraries with no world, by table and id: what an authoring tool weighs a piece of
    /// content by. Each definition's assets are those it names and what they name in turn
    /// ([`Graph::further`], as the tool has the files). One no library has is left out
    /// (`needed_by` names it as missing). Panics if the table is not keyed.
    pub fn of_definition(&self, schema: &Schema, table: usize, id: DefId) -> Vec<Pulled<K>> {
        schema
            .needed_by(table, id)
            .incoming
            .into_iter()
            .map(|(table, id, draft)| {
                let key = draft.key.clone();
                let assets = match self.on_table(schema, table) {
                    Some(on) => self.closure((on.drafted)(draft, &self.memo)),
                    None => Arc::from(Vec::new()),
                };
                Pulled { table, id, key, assets }
            })
            .collect()
    }
}

/// What a client holds of the assets its view wants, changed one diff at a time ([module
/// docs](self)): a client keeps one, asks [`Curator::due`] each frame and, when it is, gives
/// [`Curator::follow`] what [`Graph::wanted`] says now, then asks and lets go what it is told.
#[derive(Debug)]
pub struct Curator<K> {
    held: BTreeMap<K, Held>,
    /// What the last [`Curator::due`] that was due saw.
    seen: Option<Seen>,
}

/// One asset a curator holds.
#[derive(Clone, Copy, Debug)]
struct Held {
    /// The soonest it was asked at since it was first asked (or since what was loaded for it was
    /// let go while it stayed wanted at [`Need::Later`]).
    asked: Need,
    /// When it was last wanted at [`Need::Soon`] or sooner (or first asked).
    soon_ms: f64,
    /// When it was last wanted at all.
    seen_ms: f64,
}

/// What the world was when a curator last said what its view wants was due.
#[derive(Debug)]
struct Seen {
    tables: Option<ContentHash>,
    /// How many of the data's lazy files had arrived (`integra_data::arrivals`): a file come is
    /// what an asset waiting on it names ([`Graph::further`]), and what a library had nothing for.
    arrivals: u64,
    /// Every column that names definitions (`Schema::naming`, each once): its stamp, and what it
    /// names digested ([`named_digest`]) as of that stamp.
    columns: Vec<(usize, u64, u64)>,
    at_ms: f64,
}

/// What column `index` of `world` names, entity by entity (`World::named_by`), digested.
fn named_digest(world: &World, index: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    world.named_by(index, |entity, table, id| (entity, table, id).hash(&mut hasher));
    hasher.finish()
}

/// What a client is to change of what it holds ([`Curator::follow`]), each list sorted by key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changes<K> {
    /// Assets to load (or load sooner), each at how soon it is needed.
    pub ask: Vec<(K, Need)>,
    /// Assets to let go of.
    pub release: Vec<K>,
}

impl<K> Default for Changes<K> {
    fn default() -> Self {
        Changes { ask: Vec::new(), release: Vec::new() }
    }
}

impl<K: Ord + Clone> Default for Curator<K> {
    fn default() -> Self {
        Curator { held: BTreeMap::new(), seen: None }
    }
}

impl<K: Ord + Clone> Curator<K> {
    /// A curator holding nothing.
    pub fn new() -> Curator<K> {
        Curator::default()
    }

    /// What is held, each with the soonest it was asked at, sorted by key.
    pub fn held(&self) -> impl Iterator<Item = (&K, Need)> + '_ {
        self.held.iter().map(|(asset, held)| (asset, held.asked))
    }

    /// Bring what is held to `wanted` (each asset at the soonest it is needed, at `now_ms`):
    /// - ask each asset not held, at its need;
    /// - ask again each held asset wanted sooner than it was asked (`Later` → `Soon`, `Soon` →
    ///   `Now`); one wanted later than it was asked is not asked again, nor one only `Later`;
    /// - let go of each asset asked at `Soon` or sooner that has not been wanted at `Soon` or
    ///   sooner for [`IDLE_MS`] (if it is still wanted at `Later`, it stays held at `Later`: not
    ///   asked again at it, asked again if it is wanted sooner);
    /// - let go of each asset held at `Later` that nothing has wanted for [`IDLE_MS`].
    ///
    /// An asset let go and wanted again is asked again.
    pub fn follow(&mut self, wanted: &BTreeMap<K, Need>, now_ms: f64) -> Changes<K> {
        let mut changes = Changes::default();
        for (asset, &need) in wanted {
            match self.held.get_mut(asset) {
                Some(held) => {
                    held.seen_ms = now_ms;
                    if need <= Need::Soon {
                        held.soon_ms = now_ms;
                    }
                    if need < held.asked {
                        held.asked = need;
                        changes.ask.push((asset.clone(), need));
                    }
                }
                None => {
                    self.held.insert(asset.clone(), Held { asked: need, soon_ms: now_ms, seen_ms: now_ms });
                    changes.ask.push((asset.clone(), need));
                }
            }
        }
        self.held.retain(|asset, held| {
            let since = if held.asked <= Need::Soon { held.soon_ms } else { held.seen_ms };
            if now_ms - since < IDLE_MS {
                return true;
            }
            changes.release.push(asset.clone());
            // Still wanted, so at `Later`: held at it, with nothing loaded for it.
            held.asked = Need::Later;
            wanted.contains_key(asset)
        });
        changes
    }

    /// Whether what `world`'s view wants is to be worked out again at `now_ms` ([`Graph::wanted`],
    /// then [`Curator::follow`]): when it never was, when the world's tables or what a column
    /// that names definitions names changed since it last was, when a file of the data's lazy part
    /// arrived (`integra_data::arrivals`: what an asset whose file was on its way names now,
    /// [`Graph::further`], and what a library had nothing for), or when [`MOVEMENT_MS`] went by.
    /// A `true` is taken as done: the next is measured from it. Costs a stamp per column that
    /// names definitions, and for one whose stamp moved, what it names worked out again
    /// (`World::named_by`): a column written every tick (a monster's, where it goes) is most
    /// often one whose rows name what they named.
    pub fn due(&mut self, world: &World, now_ms: f64) -> bool {
        let tables = world.tables_root();
        let arrivals = integra_data::arrivals();
        if let Some(seen) = &mut self.seen
            && seen.tables == tables
            && seen.arrivals == arrivals
            && now_ms - seen.at_ms < MOVEMENT_MS
        {
            let mut named_other = false;
            for (index, stamp, digest) in &mut seen.columns {
                let now = world.column_stamp(*index);
                if now != *stamp {
                    *stamp = now;
                    let named = named_digest(world, *index);
                    named_other |= named != *digest;
                    *digest = named;
                }
            }
            if !named_other {
                return false;
            }
        }
        let mut columns: Vec<usize> = world.schema().naming().collect();
        columns.sort_unstable();
        columns.dedup();
        let columns =
            columns.into_iter().map(|index| (index, world.column_stamp(index), named_digest(world, index))).collect();
        self.seen = Some(Seen { tables, arrivals, columns, at_ms: now_ms });
        true
    }
}

thread_local! {
    /// The assets this thread used that the graph never named, since it last asked ([`miss`]).
    static MISSES: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// Note that the client used `what`, an asset the graph never named (the client's loader, where it
/// loads something not among what it was asked): in a debug build only (a release build notes
/// none), each once, at most a few hundred.
pub fn miss(what: impl Display) {
    if cfg!(debug_assertions) {
        MISSES.with_borrow_mut(|misses| {
            if misses.len() < MAX_MISSES {
                misses.insert(what.to_string());
            }
        });
    }
}

/// The misses this thread noted ([`miss`]) since it last asked, sorted: none in a release build.
/// A test asks this to say the graph names everything the client used.
pub fn take_misses() -> Vec<String> {
    MISSES.with_borrow_mut(std::mem::take).into_iter().collect()
}
