//! Every client's view of a state tick, built on the server's worker threads ([`Pool`]).
//!
//! What a client is sent is its own view of its partition (`Game::replication`,
//! `ReplicationView::snapshot`, and the signals it may know of: `ReplicationView::signals`), and
//! on a big fight cutting those views costs more than stepping the world. [`Views::build`] spreads
//! it over cores, in three steps, each waiting for the one before: every partition someone is owed
//! a view of prepares its shared indexes (one partition a worker), then the work its viewers share
//! (`ReplicationView::plan`: what each side sees) runs as independent tasks, then every viewer's
//! snapshot is cut, each through its own `ViewCache`, and its signals filtered by the same view. The
//! world is only read throughout (`World` is `Sync`, every `ReplicationView` `Send + Sync`), so
//! the simulation itself stays on its own thread and as deterministic as ever, and every byte is
//! what cutting the same views one after another on one thread writes: a view's bytes depend on
//! nothing but its world, its viewer and its cache, never on the order or the thread.
//!
//! Each step is a batch on the pool ([`Pool::each`]): the thread that builds works through it too,
//! so a build never takes longer than that thread alone would, and it wakes only the workers the
//! step's work warrants (a village's few views are cut where they are asked for; a big fight's
//! go over every core). A worker the machine does not run meanwhile holds back at most the one
//! task it claimed.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use integra_kernel::{ActorId, Game, ReplicationView, SectionMark, Signals, ViewCache, World};

use crate::pool::{Pool, Site};

/// What building views has been costing, step by step (see the module docs): what says how many
/// of a pool's workers each step of the next build is worth waking.
#[derive(Debug, Default)]
pub struct Views {
    prepare: Site,
    shared: Site,
    views: Site,
}

/// One viewer's state to build: its view of world `world` (an index into what
/// [`Views::build`] is given) through its `cache`, and of the signals `batches` (each one tick's)
/// what that view lets it know. Once built, `snapshot` holds the snapshot's bytes and `signals`
/// the signals it may know of, each batch with any encoded after the one before
/// (`Signals::encode`).
pub struct Job<'a> {
    pub world: usize,
    pub viewer: ActorId,
    pub cache: &'a mut ViewCache,
    pub batches: Vec<&'a Signals>,
    pub snapshot: Vec<u8>,
    pub signals: Vec<u8>,
    /// The snapshot's sections as its cache made them (`ViewCache::take_marks`; empty if the
    /// view kept nothing of it): what a state encoder tells unchanged sections by.
    pub marks: Vec<SectionMark>,
    /// When a worker took it up, after the snapshots were handed out, which worker, and how long
    /// it took.
    waited: Duration,
    worker: usize,
    took: Duration,
}

impl<'a> Job<'a> {
    pub fn new(world: usize, viewer: ActorId, cache: &'a mut ViewCache, batches: Vec<&'a Signals>) -> Self {
        Job {
            world,
            viewer,
            cache,
            batches,
            snapshot: Vec::new(),
            signals: Vec::new(),
            marks: Vec::new(),
            waited: Duration::ZERO,
            worker: 0,
            took: Duration::ZERO,
        }
    }
}

/// What one [`Views::build`] took. `prepare`, `shared` and `views` are wall-clock times of its
/// steps, which the calling thread waits for; `shared_work` and `work` what the shared tasks and
/// cutting the snapshots (and filtering the signals) cost all workers together (what one thread
/// would have taken), `wait` the longest any snapshot waited for a worker, and `workers` the busy
/// time over all three steps of each of the pool's threads, the building one first (a worker left
/// asleep has none).
#[derive(Clone, Debug, Default)]
pub struct Built {
    pub prepare: Duration,
    pub shared: Duration,
    pub views: Duration,
    pub shared_work: Duration,
    pub work: Duration,
    pub wait: Duration,
    pub workers: Vec<Duration>,
}

impl Views {
    pub const fn new() -> Views {
        Views { prepare: Site::new(), shared: Site::new(), views: Site::new() }
    }

    /// Build every job's snapshot of its world (`worlds[job.world]`), and its signals, on `pool`,
    /// the calling thread working on them with the workers it wakes until all are done. Only the
    /// worlds some job names are prepared.
    pub fn build<G: Game>(&self, pool: &Pool, worlds: &[&World], jobs: &mut [Job<'_>]) -> Built {
        let mut built = Built { workers: vec![Duration::ZERO; pool.threads()], ..Built::default() };
        let mut owed = vec![false; worlds.len()];
        for job in jobs.iter() {
            owed[job.world] = true;
        }
        // 1. Each partition owed a view prepares its indexes.
        let at = Instant::now();
        let prepared: Vec<OnceLock<Prepared<'_>>> = worlds.iter().map(|_| OnceLock::new()).collect();
        let owed: Vec<usize> = (0..worlds.len()).filter(|&w| owed[w]).collect();
        pool.each(&self.prepare, owed.len(), |i, worker| {
            let at = Instant::now();
            let view = G::replication(worlds[owed[i]]);
            let _ = prepared[owed[i]].set((view, worker, at.elapsed()));
        });
        built.prepare = at.elapsed();
        let mut views = Vec::with_capacity(prepared.len());
        for prepared in prepared {
            views.push(prepared.into_inner().map(|(view, worker, took)| {
                built.workers[worker] += took;
                view
            }));
        }

        // 2. What their viewers share, as tasks.
        let mut tasks = Vec::new();
        for (index, view) in views.iter_mut().enumerate() {
            let Some(view) = view else { continue };
            let viewers: Vec<ActorId> = jobs.iter().filter(|j| j.world == index).map(|j| j.viewer).collect();
            tasks.extend((0..view.plan(&viewers)).map(|task| (index, task)));
        }
        let at = Instant::now();
        let ran: Vec<OnceLock<(usize, Duration)>> = tasks.iter().map(|_| OnceLock::new()).collect();
        pool.each(&self.shared, tasks.len(), |i, worker| {
            let (index, task) = tasks[i];
            let at = Instant::now();
            views[index].as_ref().expect("planned").run(task);
            let _ = ran[i].set((worker, at.elapsed()));
        });
        built.shared = at.elapsed();
        for (worker, took) in ran.into_iter().filter_map(OnceLock::into_inner) {
            built.workers[worker] += took;
            built.shared_work += took;
        }

        // 3. Every viewer's snapshot and signals.
        let views = &views;
        let at = Instant::now();
        let cells: Vec<Mutex<&mut Job>> = jobs.iter_mut().map(Mutex::new).collect();
        pool.each(&self.views, cells.len(), |i, worker| {
            let mut job = cells[i].lock().expect("a job's own lock");
            let started = Instant::now();
            job.waited = started - at;
            job.worker = worker;
            let view = views[job.world].as_ref().expect("prepared");
            let viewer = job.viewer;
            let snapshot = view.snapshot(viewer, job.cache).into_bytes();
            job.marks = job.cache.take_marks(&snapshot).unwrap_or_default();
            job.snapshot = snapshot;
            let mut signals = Vec::new();
            // What is one client's alone goes to nobody else, whatever the game's view lets by.
            let world = worlds[job.world];
            let avatar = G::actor_entity(world, viewer);
            for batch in &job.batches {
                let seen = view.signals(viewer, batch).own_to(world.schema(), avatar);
                if !seen.is_empty() {
                    seen.encode(&mut signals);
                }
            }
            job.signals = signals;
            job.took = started.elapsed();
        });
        built.views = at.elapsed();
        drop(cells);
        for job in jobs.iter() {
            built.work += job.took;
            built.wait = built.wait.max(job.waited);
            built.workers[job.worker] += job.took;
        }
        built
    }
}

/// A world's view as a worker prepared it: which worker, and how long it took.
type Prepared<'w> = (Box<dyn ReplicationView + 'w>, usize, Duration);
