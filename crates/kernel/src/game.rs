use std::borrow::Cow;
use std::fmt::Debug;
use std::marker::PhantomData;
use std::sync::{Arc, OnceLock};

use bytemuck::Pod;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::component::Schema;
use crate::id::ActorId;
use crate::input::{ActorCommand, TickInput};
use crate::inspect::Filter;
use crate::schedule::{Schedule, StepCosts};
use crate::signal::{SignalRef, Signals};
use crate::snapshot::{Snapshot, SnapshotError, StateHash, ViewCache};
use crate::tool::{self, Tool};
use crate::world::World;

/// What one actor asks for in one tick (buttons, a move direction...). Plain data, so input logs
/// and network packets carry it as-is.
pub trait Command: Pod + Serialize + DeserializeOwned + Default + PartialEq + Debug + Send + Sync + 'static {}

impl<T: Pod + Serialize + DeserializeOwned + Default + PartialEq + Debug + Send + Sync + 'static> Command for T {}

/// A deterministic policy that can stand in for any actor.
///
/// Bots drive load tests, fill empty seats and, most importantly, continue forks: after a world
/// diverges from its recording, recorded human inputs no longer make sense (they were reactions
/// to a world that no longer exists), so forks switch actors over to bots.
pub trait Bot<C>: Send {
    fn think(&mut self, world: &World, actor: ActorId) -> C;

    /// From now on, see everyone else `ticks` behind the present of the world it thinks on, as a
    /// player behind a network link does (their client draws others a trip and a buffer in the
    /// past), and say so in its commands where the game compensates for it. 0, the default, sees
    /// the present. A bot that ignores this keeps seeing the present.
    fn sees_behind(&mut self, ticks: u32) {
        let _ = ticks;
    }
}

/// A game, as the engine sees it: a schema, a schedule and a way to build tick 0. This is the
/// simulation core, all a [`Partition`] needs to run, replay and fork a world.
///
/// What else a driver asks of a game is in traits of their own, each over `Game`, so a driver
/// bounds on just what it uses and a game implements each (empty, where every default suits it):
/// [`Hosting`](crate::Hosting) (the places a server hosts, the identities it keeps, places players
/// found), [`Observed`](crate::Observed) (episodes and watching them, chronicles, audits),
/// [`Toolkit`](crate::Toolkit) (summaries and commands as JSON, for agents and tools). What
/// drivers that draw a world ask is not the game's but its presentation's, a type of its own
/// ([`Presenter`](crate::Presenter)), so the rules carry none of it.
pub trait Game: 'static {
    type Command: Command;

    /// Stable name, written into run manifests and checked in the network handshake.
    const NAME: &'static str;
    /// Simulation rate. The kernel never reads a clock; drivers use this to pace real time.
    const TICK_HZ: u32;

    fn schema() -> Schema;
    fn schedule() -> Schedule<Self::Command>;
    /// Build tick 0. Must depend on nothing but the seed (and the game's data, `integra_data`:
    /// a server's, its clients' and a replay's alike).
    fn init(world: &mut World, seed: u64);
    /// The command each actor last had applied: how a client extrapolates actors whose newer
    /// inputs it has not received.
    fn last_commands(world: &World) -> Vec<ActorCommand<Self::Command>>;
    /// How a client guesses an actor's command it has not received yet, from the last one it
    /// knows. Continuing a movement is a good guess; repeating a one-off action (firing) is not:
    /// it would show effects that then vanish. The default repeats the command unchanged.
    fn extrapolate(command: Self::Command) -> Self::Command {
        command
    }
    /// The entities a client playing `actor` does not predict for itself, ascending: other
    /// actors' own bodies, which it only guesses at (`extrapolate`) and draws from the
    /// authoritative states. A state whose differences from the prediction all lie in their rows
    /// is taken in without a replay (`integra_client::Predictor::on_state`), so a game names only
    /// what its own player's prediction does not read back within the commands in flight: what
    /// is named here is where a client trades exactness for not replaying. The default names
    /// none: every difference replays.
    fn extrapolated(_state: &World, _predicted: &World, _actor: ActorId) -> Vec<crate::id::EntityId> {
        Vec::new()
    }
    /// What the server applies for an actor whose commands have stopped arriving for a while (a
    /// stalled link, not a late command: those repeat the last one), from the last one it had. A
    /// player cut off should come to rest, not run on into whatever is ahead. The default repeats
    /// the command unchanged.
    fn stalled(command: Self::Command) -> Self::Command {
        command
    }
    /// One command standing for two: `dropped`, which a driver lets go of unapplied (a link that
    /// stalled and recovered delivers a backlog, and the server keeps only the newest few), and
    /// `kept`, the next one it applies. A press in `dropped` must not be lost: carry what it
    /// started into `kept`. The default keeps `kept` as it is.
    fn coalesce(dropped: Self::Command, kept: Self::Command) -> Self::Command {
        let _ = dropped;
        kept
    }
    fn bot(actor: ActorId, seed: u64) -> Box<dyn Bot<Self::Command>>;

    /// What of `world` is `actor`'s own for prediction: the entities whose state follows from the
    /// actor's commands (its body, what it threw, what it holds), which a client in lite
    /// prediction compares to decide whether its prediction stands (`integra_client`'s
    /// `Prediction::Lite`); the rest of a predicted world is refreshed less often. `None`, the
    /// default, is the whole world: every byte of it is compared, as in full prediction.
    fn prediction_scope(world: &World, actor: ActorId) -> Option<Vec<crate::EntityId>> {
        let _ = (world, actor);
        None
    }

    /// Where an actor's avatar is, for measuring prediction corrections. The default: unknown,
    /// so nothing is measured.
    fn actor_position(world: &World, actor: ActorId) -> Option<crate::math::Vec3> {
        let _ = (world, actor);
        None
    }

    /// The entity an actor controls (its avatar), for tools that follow an actor through a
    /// recording or show what of it the client got wrong (`integra trace --actor`, `integra
    /// predict`). The default: unknown.
    fn actor_entity(world: &World, actor: ActorId) -> Option<crate::EntityId> {
        let _ = (world, actor);
        None
    }

    /// A value that changes whenever something the actor could not predict acts on it (being
    /// hit, say): corrections that coincide with a change are not counted as mispredictions.
    fn disturbance(world: &World, actor: ActorId) -> u64 {
        let _ = (world, actor);
        0
    }

    /// Whether `signal`, emitted in `world` (one `actor`'s client stepped, or a state it was
    /// sent), is `actor`'s own: shown as soon as its client predicts it rather than when a state
    /// carries it (`integra_client::signals`). `scope` is [`Game::prediction_scope`] of `world`,
    /// ascending. The default: a signal about an entity in it (either of its
    /// [`parties`](crate::Signal::parties)), every one where the scope is the whole world. Must
    /// depend on nothing but its arguments.
    fn owns_signal(world: &World, actor: ActorId, scope: Option<&[crate::EntityId]>, signal: &SignalRef<'_>) -> bool {
        let _ = (world, actor);
        scope.is_none_or(|scope| signal.key.parties.iter().any(|p| !p.is_none() && scope.binary_search(p).is_ok()))
    }

    /// What `viewer`'s client may know of `world`: the world with everything they must not see
    /// removed or blanked (players out of sight, other actors' secrets, the random generator's
    /// state). The server sends each client only its own view, so hidden information never
    /// leaves it; the client predicts from what is left. Runs on the server for every client,
    /// every tick, and never inside the simulation (`world(t+1)` is always computed from the
    /// full world).
    ///
    /// The default shares everything: `Cow::Borrowed`, which the server snapshots once a tick for
    /// all clients.
    fn view(world: &World, _viewer: ActorId) -> Cow<'_, World> {
        Cow::Borrowed(world)
    }

    /// Prepare shared replication indexes once per tick. The default preserves `view` semantics.
    fn replication(world: &World) -> Box<dyn ReplicationView + '_> {
        Box::new(DefaultView::<Self> { world, shared: OnceLock::new(), _game: PhantomData })
    }

    /// The content nodes `world` names (see [`content`](crate::content)): the roots, whose
    /// children follow from the store. Whatever restores a snapshot of this world needs every node
    /// reachable from them, so drivers carry them along: a server sends a client the ones it
    /// lacks before the first state that names them, a recording and a stored world write them
    /// beside their snapshots and read them back first, and every driver names them to
    /// [`content::collect`](crate::content::collect) so they are kept. Every view of a world
    /// names what the world does: content is never hidden. Must depend on nothing but `world`.
    /// It must name the world's definition tables ([`World::tables_root`], see
    /// [`table`](crate::table)); the default names only those.
    fn content(world: &World) -> Vec<crate::content::ContentHash> {
        world.tables_root().into_iter().collect()
    }

    /// Named starting worlds (levels, maps, scenarios) a driver may start from instead of
    /// [`Game::init`]. The default: none.
    fn levels() -> Vec<&'static str> {
        Vec::new()
    }
    /// Build tick 0 of a named level. Like `init`, it must depend on nothing but its arguments
    /// (and the game's data).
    fn init_level(_world: &mut World, level: &str, _seed: u64) -> Result<(), String> {
        Err(format!("`{}` has no level `{level}`", Self::NAME))
    }

    // Operator tools: what a developer, an agent or a test may do to a world that no player can
    // (see `tool`). Both run inside the simulation's contract: deterministic, recorded as ops,
    // applied by `Partition::step` in every replay.

    /// The tools this game offers operators: one catalog every interface is derived from (an
    /// agent's JSON, an in-game panel) and every use is checked against. Must depend on nothing
    /// but the game's data (ops are checked against it again when replayed). The
    /// default: none.
    fn tools() -> Vec<Tool> {
        Vec::new()
    }
    /// Use the tool named `tool` on `world`, for `actor` if the op names one (a tool that acts on
    /// a player always gets one), with `args` already checked against its parameters (defaults
    /// filled in). Runs at the start of a tick, before its systems, on the server and in every
    /// replay. Returns what it did, as JSON, for whoever asked; an `Err` must leave the world as
    /// it was. Must depend on nothing but its arguments.
    fn apply(
        _world: &mut World,
        _actor: Option<ActorId>,
        tool: &str,
        _args: &crate::tool::Args,
    ) -> Result<serde_json::Value, String> {
        Err(format!("`{}` has no tool `{tool}`", Self::NAME))
    }
}

/// Authorized snapshots backed by one tick's shared read-only preparation.
///
/// `Send + Sync`, with snapshots taken through `&self`: a driver may cut many viewers' snapshots
/// at once, on threads of its own (the server does, `integra_host::Views`), so whatever a view
/// works out once and shares between viewers is kept where that is safe to share (a `OnceLock`).
/// The bytes of every snapshot are the same however many threads cut them, and in whatever order.
pub trait ReplicationView: Send + Sync {
    /// Plan the work `viewers`' snapshots share (what one side of them sees, say), as independent
    /// tasks: returns how many. A driver runs each ([`ReplicationView::run`]) in any order, at once
    /// if it likes, before it takes their snapshots. Running none of them is allowed: a snapshot
    /// then works out what it needs itself. The default: nothing shared.
    fn plan(&mut self, _viewers: &[ActorId]) -> usize {
        0
    }

    /// Do planned task `task` (below what the last [`ReplicationView::plan`] returned).
    fn run(&self, _task: usize) {}

    /// `viewer`'s snapshot. `cache` is what the snapshots before this one for the same viewer
    /// kept (a server holds one per client, from state to state; a fresh one keeps nothing): a
    /// view that filters with a [`SnapshotFilter`](crate::SnapshotFilter) able to say what it
    /// depends on makes it with [`World::cached_snapshot`], at the cost of what changed. The
    /// bytes are the same either way.
    fn snapshot(&self, viewer: ActorId, cache: &mut ViewCache) -> Snapshot;

    /// Of `signals` (one tick's, [`crate::signal`]: of this tick or of the few since `viewer`'s
    /// last state), those `viewer`'s client may know of, judged as of this preparation's world:
    /// the same view a state of it is. The default sends every one, as the default view shares
    /// everything.
    fn signals(&self, viewer: ActorId, signals: &Signals) -> Signals {
        let _ = viewer;
        signals.clone()
    }
}

struct DefaultView<'a, G: Game + ?Sized> {
    world: &'a World,
    shared: OnceLock<Snapshot>,
    _game: PhantomData<fn(&G)>,
}

impl<G: Game + ?Sized> ReplicationView for DefaultView<'_, G> {
    fn snapshot(&self, viewer: ActorId, _: &mut ViewCache) -> Snapshot {
        match G::view(self.world, viewer) {
            Cow::Borrowed(world) if std::ptr::eq(world, self.world) => {
                self.shared.get_or_init(|| world.snapshot()).clone()
            }
            view => view.snapshot(),
        }
    }
}

/// One independently runnable piece of a game world: its state plus the schedule that advances
/// it.
///
/// This is the unit the rest of the engine works with. A live server hosts partitions, a replay
/// re-runs one from its log, a fork is a cheap copy taken at any tick, and an agent inspects and
/// edits one between ticks. The operations are the same in all of those settings.
pub struct Partition<G: Game> {
    world: World,
    schedule: Arc<Schedule<G::Command>>,
    _game: PhantomData<fn() -> G>,
}

impl<G: Game> Clone for Partition<G> {
    fn clone(&self) -> Self {
        Partition { world: self.world.clone(), schedule: self.schedule.clone(), _game: PhantomData }
    }

    /// A copy in the storage this partition holds (`World::clone_from`: it costs what differs). It
    /// keeps hearing the notes it heard, as a restore does ([`crate::notes`]).
    fn clone_from(&mut self, source: &Self) {
        self.world.clone_from(&source.world);
        self.schedule.clone_from(&source.schedule);
        self.notes_rewound();
    }
}

impl<G: Game> Partition<G> {
    /// Tick 0 of a new world.
    pub fn new(seed: u64) -> Self {
        let mut world = World::new(Arc::new(G::schema()));
        G::init(&mut world, seed);
        assert_eq!(world.tick(), 0, "Game::init must not advance the world");
        Partition { world, schedule: Arc::new(G::schedule()), _game: PhantomData }
    }

    /// A partition that starts from a world built elsewhere (a level loader, a template) instead
    /// of [`Game::init`]. Panics if the world was made with another schema than the game's: that
    /// is a programming error, not a runtime condition.
    pub fn from_world(world: World) -> Self {
        let schema = G::schema();
        assert_eq!(
            world.schema().fingerprint(),
            schema.fingerprint(),
            "a world built with another schema cannot become a `{}` partition",
            G::NAME
        );
        Partition { world, schedule: Arc::new(G::schedule()), _game: PhantomData }
    }

    /// Tick 0 of a named level (see [`Game::levels`]).
    pub fn from_level(level: &str, seed: u64) -> Result<Self, String> {
        let mut world = World::new(Arc::new(G::schema()));
        G::init_level(&mut world, level, seed)?;
        assert_eq!(world.tick(), 0, "Game::init_level must not advance the world");
        Ok(Partition::from_world(world))
    }

    /// Tick 0 of a level if one is named, else of [`Game::init`]: what drivers call.
    pub fn start(level: Option<&str>, seed: u64) -> Result<Self, String> {
        match level {
            Some(level) => Partition::from_level(level, seed),
            None => Ok(Partition::new(seed)),
        }
    }

    pub fn from_snapshot(bytes: &[u8]) -> Result<Self, SnapshotError> {
        let mut world = World::new(Arc::new(G::schema()));
        world.restore(bytes)?;
        Ok(Partition { world, schedule: Arc::new(G::schedule()), _game: PhantomData })
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    /// Direct access, for tools and agents editing a world between ticks.
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    pub fn schedule(&self) -> &Schedule<G::Command> {
        &self.schedule
    }

    /// The same world, stepped from now on (and in every fork) by `schedule` instead of the
    /// game's: for experiments that leave systems out on a server and its clients alike (a
    /// benchmark's matrix of features switched off). Nothing a driver hosts runs on one.
    pub fn with_schedule(mut self, schedule: Arc<Schedule<G::Command>>) -> Self {
        self.schedule = schedule;
        self
    }

    pub fn tick(&self) -> u64 {
        self.world.tick()
    }

    /// Advance one tick: the input's ops (operator tools) first, then the schedule.
    pub fn step(&mut self, input: &TickInput<G::Command>) {
        self.step_reporting(input);
    }

    /// [`Partition::step`], saying what became of each of the input's ops (parallel to
    /// `input.ops`): what the tool did, or why it was refused.
    pub fn step_reporting(&mut self, input: &TickInput<G::Command>) -> Vec<Result<serde_json::Value, String>> {
        assert_eq!(
            input.tick,
            self.world.tick(),
            "input for tick {} applied to a world at tick {}",
            input.tick,
            self.world.tick()
        );
        self.world.begin_signals();
        let reports = tool::apply::<G>(&mut self.world, &input.ops);
        self.schedule.run_systems(&mut self.world, input);
        reports
    }

    /// [`Partition::step_reporting`], saying what the ops and each system that ran cost by
    /// `clock` ([`StepCosts`]: the caller's clock and unit, the kernel having none). It computes
    /// exactly what the unmetered step does: the same world, the same reports.
    pub fn step_metered(
        &mut self,
        input: &TickInput<G::Command>,
        clock: &mut impl FnMut() -> u64,
        costs: &mut StepCosts,
    ) -> Vec<Result<serde_json::Value, String>> {
        assert_eq!(
            input.tick,
            self.world.tick(),
            "input for tick {} applied to a world at tick {}",
            input.tick,
            self.world.tick()
        );
        self.world.begin_signals();
        costs.begin(clock());
        let reports = tool::apply::<G>(&mut self.world, &input.ops);
        if !input.ops.is_empty() {
            costs.ended = clock();
            costs.ops = costs.ended.saturating_sub(costs.began);
        }
        self.schedule.run_systems_metered(&mut self.world, input, clock, costs);
        reports
    }

    /// [`Partition::step_reporting`], `after` shown the world once the input's ops are applied
    /// (`None`) and once each system that ran has run (its place in the schedule's systems): for
    /// the tools that say what each rule did to the world (which columns it wrote, and whether
    /// they hold anything else for it: `World::column_stamp`, `World::column_digest`). It
    /// computes exactly what the unwatched step does: the same world, the same reports.
    pub fn step_watched(
        &mut self,
        input: &TickInput<G::Command>,
        after: &mut impl FnMut(Option<usize>, &World),
    ) -> Vec<Result<serde_json::Value, String>> {
        assert_eq!(
            input.tick,
            self.world.tick(),
            "input for tick {} applied to a world at tick {}",
            input.tick,
            self.world.tick()
        );
        self.world.begin_signals();
        let reports = tool::apply::<G>(&mut self.world, &input.ops);
        after(None, &self.world);
        self.schedule.run_systems_watched(&mut self.world, input, &mut |system, world| after(Some(system), world));
        reports
    }

    pub fn snapshot(&self) -> Snapshot {
        self.world.snapshot()
    }

    /// The world a snapshot holds, in place of this one. Notes it hears ([`crate::notes`]) go on to
    /// the same sink, which forgets what it heard from the tick restored to on.
    pub fn restore(&mut self, bytes: &[u8]) -> Result<(), SnapshotError> {
        self.world.restore(bytes)?;
        self.notes_rewound();
        Ok(())
    }

    /// An independent copy that continues from this exact state. It hears no notes
    /// ([`crate::notes`]: what it says is another future's).
    pub fn fork(&self) -> Self {
        self.clone()
    }

    /// The snapshot `viewer`'s client is sent: [`Game::view`] of this world.
    pub fn view_snapshot(&self, viewer: ActorId) -> Snapshot {
        G::replication(&self.world).snapshot(viewer, &mut ViewCache::default())
    }

    pub fn hash(&self) -> StateHash {
        self.world.state_hash()
    }

    pub fn inspect(&self, filter: &Filter) -> serde_json::Value {
        self.world.inspect(filter)
    }
}
