use crate::component::Component;
use crate::input::TickInput;
use crate::world::World;

/// A system: a plain function from (world, this tick's input) to a changed world.
///
/// It is a `fn`, not a closure, on purpose: a system has nowhere to keep state of its own, so
/// all state stays in the world where snapshots can see it.
pub type SystemFn<C> = fn(&mut World, &TickInput<C>);

/// What a guarded system waits for ([`crate::Placement::when_any`],
/// [`crate::Placement::when_any_of`]): one of some components, which some entity of the world has.
/// While none has any of them, the schedule skips the system. Asking is O(1) per component (a
/// column's row count) and reads only world state, so every replica skips on the same ticks.
#[derive(Clone, Copy)]
pub struct Guard {
    /// The components' names ([`Component::NAME`]), any of which lets the system run: for tools
    /// and benches.
    pub components: &'static [&'static str],
    /// Whether some entity has one of the components now (the world entity, holding one as a
    /// resource, counts).
    pub present: fn(&World) -> bool,
}

impl Guard {
    /// The guard on component `T`.
    pub fn of<T: Component>() -> Guard {
        Guard::of_any::<(T,)>()
    }

    /// The guard on any of the components `T` lists (a tuple of one to four).
    pub fn of_any<T: AnyOf>() -> Guard {
        Guard { components: T::NAMES, present: T::present }
    }
}

/// A tuple of one to four components a guard waits for, any of them ([`Guard::of_any`]).
pub trait AnyOf {
    /// Their names, in the tuple's order.
    const NAMES: &'static [&'static str];
    /// Whether some entity has one of them.
    fn present(world: &World) -> bool;
}

macro_rules! any_of {
    ($($t:ident),+) => {
        impl<$($t: Component),+> AnyOf for ($($t,)+) {
            const NAMES: &'static [&'static str] = &[$($t::NAME),+];
            fn present(world: &World) -> bool {
                $(world.count::<$t>() > usize::from(crate::fault!("kernel.guard_skips_lone_holder")))||+
            }
        }
    };
}

any_of!(A);
any_of!(A, B);
any_of!(A, B, C);
any_of!(A, B, C, D);

pub struct System<C> {
    pub name: &'static str,
    pub run: SystemFn<C>,
    /// Skipped on a tick none of its guard's components is present when its turn comes; `None`:
    /// runs every tick.
    pub guard: Option<Guard>,
}

impl<C> Clone for System<C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<C> Copy for System<C> {}

/// What one metered step cost ([`Schedule::run_metered`], `Partition::step_metered`), in the unit
/// of the clock its caller gave it. The kernel has no clock of its own (a step is a function of
/// the world and its input, and `std::time::Instant` does not exist on wasm): the caller's clock is
/// read once when the step begins and once after each thing that ran, so each cost is the time
/// between two readings and the costs add up to `ended - began`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepCosts {
    /// The clock when the step began and when it ended: a caller timing what it does around the
    /// step goes on from these, with no reading of its own.
    pub began: u64,
    pub ended: u64,
    /// Applying the input's ops; 0 when it has none (the clock is not read for them).
    pub ops: u64,
    /// Every system that ran, in the schedule's order. A guarded system that was skipped is not
    /// here (asking its guard is counted with the next system that ran).
    pub systems: Vec<SystemCost>,
}

/// One system's run in a metered step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemCost {
    /// Its place in [`Schedule::systems`], where its name is.
    pub system: usize,
    pub spent: u64,
}

impl StepCosts {
    /// The whole step: `ended - began`.
    pub fn total(&self) -> u64 {
        self.ended.saturating_sub(self.began)
    }

    pub(crate) fn begin(&mut self, now: u64) {
        self.began = now;
        self.ended = now;
        self.ops = 0;
        self.systems.clear();
    }
}

/// How one rule wrote one column over the steps a [`WriteAudit`] saw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Written {
    /// Steps after which the column had a new [stamp](World::column_stamp): the rule took the
    /// column to write.
    pub stamped: u64,
    /// Those of them after which the column's bytes were another too.
    pub changed: u64,
}

impl Written {
    /// The writes that left the column's bytes as they were: each cost the state hash, every
    /// client's view and every memo keyed by the column's stamp the column worked out again, for
    /// nothing.
    pub fn idle(&self) -> u64 {
        self.stamped - self.changed
    }
}

/// Which columns each rule writes, and how often it writes one for nothing: a write that gives a
/// column a new [stamp](World::column_stamp) while leaving its bytes as they were (`get_mut` or
/// `insert` of the value already there, an `iter_mut` that changed no row, a countdown at zero
/// set to zero). What a step's rules leave is compared column by column, after each, by stamp
/// and then by digest ([`World::column_digest`], kept with the stamp it was taken at), so the
/// audit costs a digest of each column a rule stamped: for tests, benches and tools
/// ([`Schedule::run_audited`], or [`WriteAudit::seen`] from `Partition::step_watched`), never a
/// server's tick, which pays nothing for it.
///
/// A rule is a number the caller chooses: a system's place in [`Schedule::systems`] for
/// [`Schedule::run_audited`].
#[derive(Clone, Debug, Default)]
pub struct WriteAudit {
    /// Each column's stamp and digest as the last rule seen left it.
    held: Vec<(u64, u128)>,
    /// By rule, by column.
    written: Vec<Vec<Written>>,
}

impl WriteAudit {
    pub fn new() -> WriteAudit {
        WriteAudit::default()
    }

    /// Take every column of `world` as it is now: what the next [`WriteAudit::seen`] compares
    /// with, so that what was done to the world since (between two steps) is no rule's.
    pub fn take(&mut self, world: &World) {
        let columns = world.schema().components().len();
        self.held.clear();
        self.held.extend((0..columns).map(|c| (world.column_stamp(c), world.column_digest(c))));
    }

    /// What `rule` left of `world` since the last [`WriteAudit::take`] or `seen`: each column
    /// whose stamp is another counts as stamped by it, and as changed if its digest is another
    /// too. Without a `take` first, every column counts as changed.
    pub fn seen(&mut self, rule: usize, world: &World) {
        let columns = world.schema().components().len();
        self.held.resize(columns, (0, 0));
        if self.written.len() <= rule {
            self.written.resize(rule + 1, Vec::new());
        }
        let written = &mut self.written[rule];
        written.resize(columns, Written::default());
        for (column, (stamp, digest)) in self.held.iter_mut().enumerate() {
            let now = world.column_stamp(column);
            if now == *stamp {
                continue;
            }
            let bytes = world.column_digest(column);
            written[column].stamped += 1;
            written[column].changed += u64::from(bytes != *digest);
            (*stamp, *digest) = (now, if crate::fault!("kernel.audit_keeps_first_digest") { *digest } else { bytes });
        }
    }

    /// Every column a rule stamped, as `(rule, column, how)`: by rule, then by the column's place
    /// in the schema.
    pub fn written(&self) -> impl Iterator<Item = (usize, usize, Written)> + '_ {
        self.written.iter().enumerate().flat_map(|(rule, row)| {
            row.iter().enumerate().filter(|(_, w)| w.stamped > 0).map(move |(column, &w)| (rule, column, w))
        })
    }

    /// Those of them a rule wrote for nothing at least once ([`Written::idle`]).
    pub fn idle(&self) -> impl Iterator<Item = (usize, usize, Written)> + '_ {
        self.written().filter(|(_, _, w)| w.idle() > 0)
    }
}

/// The systems of a game, in the one order they always run.
pub struct Schedule<C> {
    systems: Vec<System<C>>,
}

impl<C> Default for Schedule<C> {
    fn default() -> Self {
        Schedule { systems: Vec::new() }
    }
}

impl<C> Schedule<C> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a system that runs every tick; it runs after every system added before it.
    pub fn add(self, name: &'static str, run: SystemFn<C>) -> Self {
        self.push(System { name, run, guard: None })
    }

    /// Append a system as it is, its guard with it (a schedule made of another's systems).
    pub fn push(mut self, system: System<C>) -> Self {
        assert!(self.systems.iter().all(|s| s.name != system.name), "system `{}` is added twice", system.name);
        self.systems.push(system);
        self
    }

    pub fn systems(&self) -> &[System<C>] {
        &self.systems
    }

    /// Advance the world by one tick. It starts with no signals (`World::begin_signals`) and
    /// ends holding what its systems emitted.
    pub fn run(&self, world: &mut World, input: &TickInput<C>) {
        world.begin_signals();
        self.run_systems(world, input);
    }

    /// [`Schedule::run`] on a world whose signals for this tick were already begun (a
    /// partition's ops may emit before its systems).
    pub(crate) fn run_systems(&self, world: &mut World, input: &TickInput<C>) {
        assert_eq!(input.tick, world.tick, "input for tick {} applied to a world at tick {}", input.tick, world.tick);
        for system in &self.systems {
            if system.guard.is_some_and(|guard| !(guard.present)(world)) {
                continue;
            }
            (system.run)(world, input);
        }
        world.settle();
        world.tick += 1;
    }

    /// [`Schedule::run`], saying what each system that ran cost by `clock` (any monotonic count:
    /// the caller's unit is the costs'). The world it leaves is the one [`Schedule::run`] leaves:
    /// the clock is read between systems and nothing of it reaches them. `costs` is overwritten
    /// (its buffer kept, so a caller metering every tick allocates once).
    pub fn run_metered(
        &self,
        world: &mut World,
        input: &TickInput<C>,
        clock: &mut impl FnMut() -> u64,
        costs: &mut StepCosts,
    ) {
        world.begin_signals();
        costs.begin(clock());
        self.run_systems_metered(world, input, clock, costs);
    }

    /// [`Schedule::run`], what each system that ran wrote told to `audit` ([`WriteAudit::seen`],
    /// the system by its place in [`Schedule::systems`]): which columns it stamped, and whether
    /// it left their bytes another. The world it leaves is the one [`Schedule::run`] leaves (the
    /// audit reads stamps and digests, which are not state); what was done to the world before
    /// the step is no system's ([`WriteAudit::take`]).
    pub fn run_audited(&self, world: &mut World, input: &TickInput<C>, audit: &mut WriteAudit) {
        world.begin_signals();
        audit.take(world);
        self.run_systems_watched(world, input, &mut |index, world| audit.seen(index, world));
    }

    /// [`Schedule::run_systems`], each system that ran timed from `costs.ended` (the last reading
    /// of `clock`) on.
    pub(crate) fn run_systems_metered(
        &self,
        world: &mut World,
        input: &TickInput<C>,
        clock: &mut impl FnMut() -> u64,
        costs: &mut StepCosts,
    ) {
        let mut last = costs.ended;
        self.run_systems_watched(world, input, &mut |index, _| {
            let now = clock();
            costs.systems.push(SystemCost { system: index, spent: now.saturating_sub(last) });
            last = now;
        });
        costs.ended = last;
    }

    /// [`Schedule::run_systems`], `after` told of each system that ran (its place in
    /// [`Schedule::systems`]) once it has, and shown the world as it left it.
    pub(crate) fn run_systems_watched(
        &self,
        world: &mut World,
        input: &TickInput<C>,
        after: &mut impl FnMut(usize, &World),
    ) {
        assert_eq!(input.tick, world.tick, "input for tick {} applied to a world at tick {}", input.tick, world.tick);
        for (index, system) in self.systems.iter().enumerate() {
            if system.guard.is_some_and(|g| !(g.present)(world) && !crate::fault!("kernel.watched_step_runs_guarded")) {
                continue;
            }
            (system.run)(world, input);
            after(index, world);
        }
        world.settle();
        world.tick += 1;
    }
}
