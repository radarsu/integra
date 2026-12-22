//! A game made of features that register themselves.
//!
//! A [`Plugin`] is one feature's registration: the components it owns, the systems it runs and
//! the operator tools it offers ([`Rules::tool`]), written in the feature's own module. A game
//! lists its plugins once (by name, in any order that suits it) and builds its [`Schema`],
//! [`Schedule`] and tool catalog from them with [`Rules`], so adding a feature adds a module and
//! one line to that list, and nothing else.
//!
//! Where a system runs is said by the system, not by its place in a list: each names the systems
//! it runs [`after`](Placement::after) or [`before`](Placement::before). The schedule is the one
//! order that keeps every such constraint; where they leave a choice, systems registered earlier
//! (an earlier plugin, or earlier in the same plugin) run first. So the order is total and the
//! same in every build that registers the same plugins, which is what determinism needs
//! (invariant 4 of the crate docs); a constraint naming a system nobody registered, or a cycle,
//! is a programming error and panics when the rules are built.
//!
//! A system may also name what it waits for ([`Placement::when_any`], or one of several:
//! [`Placement::when_any_of`]): a component without which it has nothing to do. The schedule skips
//! it on every tick no entity has that component when its turn comes ([`Guard`]: a row count), so
//! a mechanism nobody in the world is using costs nothing a tick. The guard reads only world state,
//! so a server and every client predicting it skip on the same ticks, and a skipped system keeps its
//! place in the order.

use std::collections::{BTreeMap, BTreeSet};
use std::marker::PhantomData;

use crate::component::{Component, Schema, SchemaBuilder};
use crate::def::{Def, DefId, Defs, Draft, Library, Provenance};
use crate::schedule::{AnyOf, Guard, Schedule, System, SystemFn};
use crate::tool::{Tool, ToolFn};
use crate::view::View;
use crate::world::World;

/// One feature of a game: registers the components it owns and the systems it runs.
pub type Plugin<C> = fn(&mut Rules<C>);

/// A game's components and systems, as its plugins register them.
pub struct Rules<C> {
    schema: Option<SchemaBuilder>,
    systems: Vec<Placed<C>>,
    /// Whether any edge is registered ([`Rules::edge`]).
    edges: bool,
    /// Whether any kind of letter is registered ([`Rules::letter`], [`Rules::mirror`]).
    mail: bool,
    /// Whether any mirrored table is registered ([`Rules::mirror`]).
    mirrors: bool,
    tools: Vec<(Tool, ToolFn)>,
    /// The keyed definition tables whose definitions are data files ([`Definitions::files`]).
    files: Vec<DefFiles>,
    settings: Vec<crate::setting::SettingFile>,
}

struct Placed<C> {
    name: &'static str,
    run: SystemFn<C>,
    after: Vec<&'static str>,
    before: Vec<&'static str>,
    guard: Option<Guard>,
}

/// Where a system just registered runs, relative to others (by their names).
pub struct Placement<'a, C> {
    rules: &'a mut Rules<C>,
    index: usize,
}

impl<C> Placement<'_, C> {
    /// Runs after `system` (in the same tick).
    pub fn after(self, system: &'static str) -> Self {
        self.rules.systems[self.index].after.push(system);
        self
    }

    /// Runs before `system` (in the same tick).
    pub fn before(self, system: &'static str) -> Self {
        self.rules.systems[self.index].before.push(system);
        self
    }

    /// Runs only on a tick some entity has a `T` when its turn comes ([`Guard`]); on any other
    /// the schedule skips it without calling it. For a system that provably does nothing at all
    /// (changes no state, emits no signal, advances no timer or resource) while no entity has
    /// `T`: then skipping it is the same world, and a mechanism nobody in the world uses costs a
    /// row count a tick instead of its queries. Not for a system that also acts without a `T`
    /// (spawns from a resource or a level, ticks a clock, reads players or events for something
    /// else): it would stop doing that. One guard a system.
    pub fn when_any<T: Component>(self) -> Self {
        let placed = &mut self.rules.systems[self.index];
        assert!(placed.guard.is_none(), "system `{}` already has a guard", placed.name);
        placed.guard = Some(Guard::of::<T>());
        self
    }

    /// Runs only on a tick some entity has one of the components `T` lists (a tuple of one to
    /// four, `when_any_of::<(Kunai, Returning)>()`) when its turn comes; on any other the schedule
    /// skips it. [`Placement::when_any`] for a mechanism with several kinds of thing in play, each
    /// of which gives it work: the same rule holds, it must do nothing at all while none of them
    /// exists. One guard a system.
    pub fn when_any_of<T: AnyOf>(self) -> Self {
        let placed = &mut self.rules.systems[self.index];
        assert!(placed.guard.is_none(), "system `{}` already has a guard", placed.name);
        placed.guard = Some(Guard::of_any::<T>());
        self
    }
}

impl<C> Rules<C> {
    /// The rules `plugins` register, each run once, in the order given.
    pub fn of(plugins: &[Plugin<C>]) -> Rules<C> {
        let mut rules = Rules {
            schema: Some(Schema::builder()),
            systems: Vec::new(),
            edges: false,
            mail: false,
            mirrors: false,
            tools: Vec::new(),
            files: Vec::new(),
            settings: Vec::new(),
        };
        for plugin in plugins {
            plugin(&mut rules);
        }
        rules
    }

    /// A component this feature owns, sent as `view` says ([`crate::view`]).
    pub fn component<T: Component>(&mut self, view: View) -> &mut Self {
        self.schema = Some(self.builder().component::<T>(view));
        self
    }

    /// A definition table this feature owns ([`crate::table`]).
    pub fn table<T: Component>(&mut self) -> &mut Self {
        self.schema = Some(self.builder().table::<T>());
        self
    }

    /// A setting this feature plays by ([`crate::setting`]): the build's `T` until a world is given
    /// another; its file reloaded in a running world with the rest of the game's data
    /// ([`Rules::setting_files`]).
    pub fn setting<T: crate::setting::Setting + PartialEq>(&mut self) -> &mut Self {
        self.schema = Some(self.builder().setting::<T>());
        self.settings.push(crate::setting::SettingFile::of::<T>());
        self
    }

    /// A keyed definition table this feature owns ([`crate::def`]), given from `library` when a
    /// world needs one it does not hold ([`crate::closure`]); say where its data files are with
    /// [`Definitions::files`].
    pub fn definitions<T: Def>(&mut self, library: Library<T>) -> Definitions<'_, C, T> {
        self.schema = Some(self.builder().definitions::<T>(library));
        Definitions { rules: self, library, table: PhantomData }
    }

    /// What a component (or resource) of this feature names: the definitions a world holding one
    /// must hold too ([`crate::closure`]), registered beside the component.
    pub fn needs<T: Component>(&mut self, needs: fn(&T, &mut crate::closure::Needs)) -> &mut Self {
        self.schema = Some(self.builder().needs::<T>(needs));
        self
    }

    /// What an identity's record names, which the rules give it when it joins: held ahead of the
    /// join ([`crate::closure`]).
    pub fn arrival_needs(&mut self, needs: fn(&crate::Record, &mut crate::closure::Needs)) -> &mut Self {
        self.schema = Some(self.builder().arrival_needs(needs));
        self
    }

    /// A signal kind this feature emits ([`crate::signal`]).
    pub fn signal<T: crate::Signal>(&mut self) -> &mut Self {
        self.schema = Some(self.builder().signal::<T>());
        self
    }

    /// An edge this feature reads ([`crate::edge`]): what it emits when a component changes over a
    /// step. The first edge registered adds the two systems that keep and compare what edges
    /// read: `edges.before`, first in every tick, and `edges`, last.
    pub fn edge<E: crate::Edge>(&mut self) -> &mut Self {
        self.schema = Some(self.builder().edge::<E>());
        self.edges = true;
        self
    }

    /// A kind of letter this feature posts to other partitions ([`crate::mail`]): its component
    /// (never sent to a client) and what it says as it goes. The first one registered adds the
    /// outbox (its lanes, and the `mail` system, early in every tick: what went after the last
    /// tick is gone) and makes [`Hosting::messages`](crate::Hosting::messages) say what goes.
    pub fn letter<L: crate::mail::Letter>(&mut self) -> &mut Self {
        self.schema = Some(self.builder().letter::<L>());
        self.mail = true;
        self
    }

    /// A table this feature keeps and other partitions keep a copy of ([`crate::mail::mirror`]),
    /// sent with [`World::sweep`](crate::World::sweep): its pages, a kind of letter (as
    /// [`Rules::letter`] adds one), and the laps owed of it. The first one registered adds the
    /// `mail.pages` system, last in every tick a lap is owed: it posts the pages the tick's letters
    /// leave room for.
    pub fn mirror<M: crate::mail::Mirror>(&mut self) -> &mut Self {
        self.schema = Some(self.builder().mirror::<M>());
        self.mail = true;
        self.mirrors = true;
        self
    }

    /// What this feature does to a world loaded from storage, before it is stepped
    /// ([`Hosting::restored`](crate::Hosting::restored), whose default runs every feature's, in
    /// registration order): its transient state cleaned up (nobody is connected to a restored
    /// world), or the world refused, with why, when the build cannot take it on. Under a name of
    /// its own, which an operator's log tells what it did by ([`Restore`](crate::hosting::Restore)).
    pub fn restored(&mut self, name: &'static str, run: crate::hosting::Restore) -> &mut Self {
        self.schema = Some(self.builder().restored(name, run));
        self
    }

    /// How this feature builds the instances the rules send actors to by names of its own
    /// ([`Hosting::instance`](crate::Hosting::instance), whose default asks every feature's, in
    /// registration order): `build` answers for its names and says `None` to any other.
    pub fn instance(&mut self, build: crate::hosting::BuildInstance) -> &mut Self {
        self.schema = Some(self.builder().instance(build));
        self
    }

    /// Something actors may ask of this feature once ([`crate::ask`]): what `T` says it is, carried
    /// out by a system of its own named [`Ask::NAME`](crate::Ask::NAME); place it with the
    /// [`Placement`] returned.
    pub fn ask<T: crate::Ask>(&mut self) -> Placement<'_, C> {
        self.schema = Some(self.builder().ask::<T>());
        self.system(T::NAME, crate::ask::carry_out::<T, C>)
    }

    /// Whom an actor's asks are carried out for ([`crate::ask`]): the entity it plays, or none while
    /// none may be (it plays nobody here, the world is held still). A game with asks says it once.
    pub fn askers(&mut self, asker: crate::ask::Asker) -> &mut Self {
        self.schema = Some(self.builder().askers(asker));
        self
    }

    /// Components registered by a library, through its own registration function (one that takes
    /// a [`SchemaBuilder`] and returns it).
    pub fn components(&mut self, register: impl FnOnce(SchemaBuilder) -> SchemaBuilder) -> &mut Self {
        self.schema = Some(register(self.builder()));
        self
    }

    /// A system this feature runs, named as the schedule and tools know it; place it with the
    /// [`Placement`] returned.
    pub fn system(&mut self, name: &'static str, run: SystemFn<C>) -> Placement<'_, C> {
        assert!(self.systems.iter().all(|s| s.name != name), "system `{name}` is registered twice");
        self.systems.push(Placed { name, run, after: Vec::new(), before: Vec::new(), guard: None });
        let index = self.systems.len() - 1;
        Placement { rules: self, index }
    }

    /// An operator tool this feature offers ([`crate::tool`]), with what using it does: `run` gets
    /// the op's actor and its arguments (already checked against the tool's parameters). A game
    /// serves the catalog [`Rules::tools`] gathers as its `Game::tools`, and dispatches
    /// `Game::apply` to the tool's `run`.
    pub fn tool(&mut self, tool: Tool, run: ToolFn) -> &mut Self {
        assert!(self.tools.iter().all(|(t, _)| t.name != tool.name), "tool `{}` is registered twice", tool.name);
        self.tools.push((tool, run));
        self
    }

    /// Every tool registered, with what it runs, in registration order.
    pub fn tools(self) -> Vec<(Tool, ToolFn)> {
        self.tools
    }

    /// Every keyed definition table whose definitions are data files ([`Definitions::files`]), in
    /// registration order.
    pub fn definition_files(self) -> Vec<DefFiles> {
        self.files
    }

    /// Every setting's file, as the features registered them ([`Rules::setting`]).
    pub fn setting_files(self) -> Vec<crate::setting::SettingFile> {
        self.settings
    }

    fn builder(&mut self) -> SchemaBuilder {
        self.schema.take().expect("the schema builder is always there between calls")
    }

    pub fn schema(mut self) -> Schema {
        self.builder().build()
    }

    /// Every system registered, in the one order that keeps every constraint (ties: registration
    /// order, [`order`]). Panics on a constraint naming no registered system, and on a cycle.
    pub fn schedule(self) -> Schedule<C> {
        let placings: Vec<Placing<'_>> =
            self.systems.iter().map(|s| Placing { name: s.name, after: &s.after, before: &s.before }).collect();
        let ordered = match order(&placings) {
            Ok(ordered) => ordered,
            Err(Unordered::Unknown { by, name }) => {
                panic!("system `{by}` is placed against `{name}`, which nobody registers")
            }
            Err(Unordered::Cycle(stuck)) => panic!("systems placed in a cycle: {}", stuck.join(", ")),
        };
        let mut schedule = Schedule::new();
        if self.edges {
            schedule = schedule.push(System { name: "edges.before", run: crate::edge::before::<C>, guard: None });
        }
        if self.mail {
            let guard = Some(Guard::of_any::<(crate::mail::Prompt, crate::mail::Patient)>());
            schedule = schedule.push(System { name: "mail", run: crate::mail::went::<C>, guard });
        }
        for i in ordered {
            let s = &self.systems[i];
            schedule = schedule.push(System { name: s.name, run: s.run, guard: s.guard });
        }
        if self.mirrors {
            let guard = Some(Guard::of::<crate::mail::Lap>());
            schedule = schedule.push(System { name: "mail.pages", run: crate::mail::post_pages::<C>, guard });
        }
        if self.edges {
            schedule = schedule.push(System { name: "edges", run: crate::edge::after::<C>, guard: None });
        }
        schedule
    }
}

/// Something named, placed against others by their names: it comes after each of `after` and
/// before each of `before` ([`order`]).
#[derive(Clone, Copy, Debug)]
pub struct Placing<'a> {
    pub name: &'a str,
    pub after: &'a [&'a str],
    pub before: &'a [&'a str],
}

/// Why named things could not be put in one order ([`order`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unordered<'a> {
    /// `by` is placed against `name`, which none of them is.
    Unknown { by: &'a str, name: &'a str },
    /// These are placed in a cycle (each waits on another of them), in the order given.
    Cycle(Vec<&'a str>),
}

/// The one order of `placings` (their indices) that keeps every constraint they name, where they
/// leave a choice the one given first coming first: the order systems run in
/// ([`Rules::schedule`]), and any other set of named steps placed against each other (a client's
/// loading steps). The same placings give the same order in every build.
pub fn order<'a>(placings: &[Placing<'a>]) -> Result<Vec<usize>, Unordered<'a>> {
    let index: BTreeMap<&str, usize> = placings.iter().enumerate().map(|(i, p)| (p.name, i)).collect();
    let find = |name: &'a str, by: &'a str| index.get(name).copied().ok_or(Unordered::Unknown { by, name });
    // successors[a] holds b when a must come before b.
    let mut successors = vec![BTreeSet::new(); placings.len()];
    for (i, p) in placings.iter().enumerate() {
        for &name in p.after {
            successors[find(name, p.name)?].insert(i);
        }
        for &name in p.before {
            successors[i].insert(find(name, p.name)?);
        }
    }
    let mut waiting = vec![0usize; placings.len()];
    for next in &successors {
        for &b in next {
            waiting[b] += 1;
        }
    }
    let mut ready: BTreeSet<usize> = (0..placings.len()).filter(|&i| waiting[i] == 0).collect();
    let mut ordered = Vec::with_capacity(placings.len());
    while let Some(i) = ready.pop_first() {
        ordered.push(i);
        for &b in &successors[i] {
            waiting[b] -= 1;
            if waiting[b] == 0 {
                ready.insert(b);
            }
        }
    }
    if ordered.len() < placings.len() {
        let stuck = placings.iter().enumerate().filter(|&(i, _)| waiting[i] > 0).map(|(_, p)| p.name).collect();
        return Err(Unordered::Cycle(stuck));
    }
    Ok(ordered)
}

/// A keyed definition table just registered ([`Rules::definitions`]).
pub struct Definitions<'a, C, T> {
    rules: &'a mut Rules<C>,
    library: Library<T>,
    table: PhantomData<fn() -> T>,
}

impl<C, T: Def> Definitions<'_, C, T> {
    /// Its definitions are the game's data files `<dir>/<key>.json` (`dir` relative to the game's
    /// data root; only the files directly in it), each read by `parse` from its key and its text:
    /// what lets a running world follow the files as they change ([`DefFiles`]).
    pub fn files(self, dir: &'static str, parse: fn(&str, &str) -> Result<T, String>) {
        let library = self.library;
        self.rules.files.push(DefFiles {
            table: T::NAME,
            dir,
            read: Box::new(move |world, files| read_files(world, files, library, parse)),
            build: Box::new(move |world| {
                let held = world.defs::<T>().ids().iter().filter_map(|&id| library(id)).collect::<Vec<_>>();
                follow(Defs::from_drafts(held).expect("the build's definitions have distinct ids"))
            }),
        });
    }
}

/// A keyed definition table whose definitions are data files ([`Definitions::files`]), without
/// naming its type: how a world follows them (live data, a stored world loaded by another build).
pub struct DefFiles {
    /// The table's name.
    pub table: &'static str,
    /// The directory its files are in, relative to the game's data root.
    pub dir: &'static str,
    read: Box<ReadFiles>,
    build: Box<dyn Fn(&World) -> Follow + Send + Sync>,
}

/// How a [`DefFiles`] reads its files for a world.
type ReadFiles = dyn Fn(&World, &[(&str, &str)]) -> Result<Follow, String> + Send + Sync;

/// What a [`Follow`] does to a world.
type Apply = dyn FnOnce(&mut World) -> Result<Vec<String>, String>;

impl DefFiles {
    /// The definitions `files` make (`(name, text)`, every file directly in [`DefFiles::dir`]
    /// as it is now), for `world` to follow: refused if one does not parse, or if a file is
    /// added, taken away or renamed against the build's (its library's), whose presentation
    /// clients read from the data they loaded.
    pub fn read(&self, world: &World, files: &[(&str, &str)]) -> Result<Follow, String> {
        (self.read)(world, files).map_err(|e| format!("{}/{e}", self.dir))
    }

    /// The build's definitions (its library's) of those `world` holds, for it to follow: one the
    /// build no longer has goes.
    pub fn build(&self, world: &World) -> Follow {
        (self.build)(world)
    }
}

/// Definitions read for a world to follow ([`DefFiles`]).
pub struct Follow(Box<Apply>);

impl Follow {
    /// The world's definitions made these (`World::follow_build`, the files winning over one the
    /// world made of the same key): those it holds as they are now, those gone taken away, and
    /// those it needs and does not hold put in. The keys of those that changed.
    pub fn apply(self, world: &mut World) -> Result<Vec<String>, String> {
        (self.0)(world)
    }
}

fn follow<T: Def>(build: Defs<T>) -> Follow {
    Follow(Box::new(move |world| {
        let table = world.schema().table_index::<T>();
        let needed = world.needed(|_| {});
        let keys: Vec<&str> =
            build.entries().filter(|(d, _)| needed.wanted[table].contains(&d.id)).map(|(d, _)| &*d.key).collect();
        world.follow_build(&build, &keys, true)
    }))
}

fn read_files<T: Def>(
    world: &World,
    files: &[(&str, &str)],
    library: Library<T>,
    parse: fn(&str, &str) -> Result<T, String>,
) -> Result<Follow, String> {
    let mut drafts = Vec::new();
    for &(name, text) in files {
        let Some(key) = name.strip_suffix(".json") else { continue };
        if library(DefId::of(key)).is_none() {
            return Err(format!("{name}: adding or renaming a file needs a rebuild"));
        }
        let row = parse(key, text).map_err(|e| format!("{name}: {e}"))?;
        drafts.push(Draft { key: key.to_string(), provenance: Provenance::Data, row, source: text.to_string() });
    }
    let held = world.defs::<T>();
    if let Some((gone, _)) = held.entries().find(|(d, _)| {
        d.provenance == Provenance::Data && library(d.id).is_some() && !drafts.iter().any(|f| *f.key == *d.key)
    }) {
        return Err(format!("{}.json: removing or renaming a file needs a rebuild", gone.key));
    }
    Ok(follow(Defs::from_drafts(drafts)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placing<'a>(name: &'a str, after: &'a [&'a str], before: &'a [&'a str]) -> Placing<'a> {
        Placing { name, after, before }
    }

    #[test]
    fn named_things_are_ordered_by_their_constraints_and_else_as_given() {
        let placings = [
            placing("sound", &["characters"], &[]),
            placing("characters", &["matter"], &[]),
            placing("matter", &[], &[]),
            placing("props", &[], &["sound"]),
        ];
        // `matter` and `props` wait for nobody; `characters`, freed by `matter`, was given before
        // `props`, and `sound` waits for both.
        assert_eq!(order(&placings), Ok(vec![2, 1, 3, 0]));
    }

    #[test]
    fn an_unknown_name_or_a_cycle_is_no_order() {
        let unknown = [placing("a", &["nobody"], &[])];
        assert_eq!(order(&unknown), Err(Unordered::Unknown { by: "a", name: "nobody" }));
        let cycle = [placing("free", &[], &[]), placing("a", &["b"], &[]), placing("b", &["a"], &[])];
        assert_eq!(order(&cycle), Err(Unordered::Cycle(vec!["a", "b"])));
        assert_eq!(order(&[]), Ok(Vec::new()));
    }
}
