//! The worker threads a server's batches run on: the partitions stepped side by side, every
//! client's view of a state tick ([`Views`](crate::Views)).
//!
//! That work comes as batches of independent tasks, tiny to medium, 30 to 60 times a second, each
//! holding up a tick while it runs. So:
//!
//! - **The workers are made once and sleep between batches** (parked on a futex, `thread::park`):
//!   no thread is made for a batch, and an idle pool costs nothing. A worker lives as long as the
//!   pool, so its allocator caches and its stack stay warm.
//! - **The calling thread takes part.** It runs tasks as the workers do, so a batch never takes
//!   longer than the caller alone would, and one that gets no help costs it no more than a loop.
//! - **Tasks are claimed, not handed out**: every thread on a batch takes the next index off an
//!   atomic counter until none is left. A worker the machine does not run holds back at most the
//!   one task it claimed, never a share given to it in advance; one that was woken but has not
//!   come to the batch by the time its tasks are done is called off rather than waited for.
//! - **Only as many workers are woken as the work warrants**: none for a batch of one, and one
//!   for every [`GRAIN`] of work the batch is expected to leave for others while the calling
//!   thread runs its longest task, by what its call site's tasks have been costing (a [`Site`]:
//!   moving averages, measured on every batch). So a village's views, or one heavy partition
//!   beside a few light ones, run right on the calling thread, and a fight's views on every
//!   core. The lowest workers are woken first, so a pool with more threads than its work ever
//!   needs leaves the rest asleep for good.
//! - **Nobody spins.** A worker with no batch sleeps at once, and the calling thread sleeps while
//!   the last workers finish the task each claimed. Measured (`GRAIN`), a worker kept spinning
//!   for the next batch a few dozen microseconds cost a fifth more CPU for nothing a tick would
//!   notice.
//!
//! What a batch computes never depends on any of this: each task is run exactly once, with its
//! index, and [`Pool::map`] returns the results in the items' order, as running them one after
//! another would. A task that panics stops the batch (no further task is started), and the panic
//! goes on in the calling thread once every thread on the batch has left it.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

/// The work a batch must be expected to leave for others (all of it but its longest task, which
/// the calling thread may as well run) for each worker woken to help with it (see the module
/// docs): a batch expected to leave less gets none.
///
/// Waking a sleeping thread is not free, and neither is the work it then takes. Measured on a
/// 16-core virtual machine, a batch every tick: `unpark` took the caller about 20 µs for each
/// worker, the worker came to the batch 60 µs after it (90 µs one time in ten), and the pair
/// cost about 30 µs of CPU; and work spread over cores woken for it cost more CPU than the same
/// work on one. A server stepping eight battles (4.5 ms of steps a tick) took 36 % of a core and
/// a 4.9 ms tick on one thread; with a grain of 3 ms, 38 % and 3.0 ms; of 2 ms, 42 % and 2.7 ms;
/// of 1.5 ms, 44 % and 2.3 ms; of 1 ms, 51 % and 2.0 ms; of 0.5 ms, 60 % and 2.0 ms still. So a
/// millisecond: the largest share that cost the tick nothing. A worker's wake is then under a
/// tenth of its share in time and 3 % of it in CPU, a batch that has the workers is over in
/// about a millisecond or its longest task, whichever is longer, and what stays on the caller
/// unhelped is at most 6 % of a 60 Hz tick.
pub const GRAIN: Duration = Duration::from_millis(1);

/// What one call site's tasks have been costing: moving averages of the time a task took and of
/// the longest task of a batch, over its batches ([`Pool::each`] measures every one). A call site
/// keeps one for as long as it runs batches, and nothing else shares it.
#[derive(Debug, Default)]
pub struct Site {
    /// Nanoseconds a task; 0 until a batch was measured.
    cost: AtomicU64,
    /// Nanoseconds the longest task of a batch.
    longest: AtomicU64,
}

impl Site {
    pub const fn new() -> Site {
        Site { cost: AtomicU64::new(0), longest: AtomicU64::new(0) }
    }

    /// What a task of this site is expected to cost (nothing before its first batch, which so
    /// runs on the calling thread and is measured there).
    pub fn cost(&self) -> Duration {
        Duration::from_nanos(self.cost.load(Ordering::Relaxed))
    }

    /// The longest task of a batch of this site is expected to take this.
    pub fn longest(&self) -> Duration {
        Duration::from_nanos(self.longest.load(Ordering::Relaxed))
    }

    /// The work a batch of `n` tasks is expected to leave for others while one thread runs its
    /// longest task, in nanoseconds.
    fn spare(&self, n: usize) -> u64 {
        let all = self.cost.load(Ordering::Relaxed).saturating_mul(n as u64);
        all.saturating_sub(self.longest.load(Ordering::Relaxed))
    }

    /// A batch of `n` tasks ran as `ran` says.
    fn measured(&self, n: usize, ran: &Ran) {
        // A quarter of the way to each new measure: steady over a noisy tick, and following a
        // load that changed within a few batches.
        let toward = |kept: &AtomicU64, sample: u64| {
            let average = match kept.load(Ordering::Relaxed) {
                0 => sample,
                was => was - was / 4 + sample / 4,
            };
            kept.store(average.max(1), Ordering::Relaxed);
        };
        toward(&self.cost, ran.work.as_nanos() as u64 / n as u64);
        toward(&self.longest, ran.longest.as_nanos() as u64);
    }
}

/// How one batch ran.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ran {
    /// The workers woken to help the calling thread with it.
    pub helpers: usize,
    /// What its tasks took every thread on it together: what one thread would have taken, were
    /// they as fast there (a task that waited for another, or was slowed by it, counts that too).
    pub work: Duration,
    /// What its longest task took.
    pub longest: Duration,
}

/// A pool of threads (see the module docs): the thread that runs a batch, and workers named
/// `worker-<n>` (from 1) that help it. Dropping it ends them.
pub struct Pool {
    workers: Vec<Worker>,
    shared: Arc<Shared>,
    grain: u64,
}

struct Worker {
    seat: Arc<Seat>,
    thread: Option<JoinHandle<()>>,
}

/// What a worker is told.
struct Seat {
    /// The batch it is asked to help with (null: none). The caller puts it here and wakes the
    /// worker; whoever takes it out first (the worker, to help; the caller, calling it off) has
    /// it.
    batch: AtomicPtr<Batch<'static>>,
    /// The pool is dropped: leave.
    stop: AtomicBool,
}

/// What the workers of a pool share with the thread running a batch on it.
#[derive(Default)]
struct Shared {
    /// A batch has workers asked to help: the pool has one such batch at a time (another thread's
    /// meanwhile, or one a task starts, runs on its caller alone).
    busy: AtomicBool,
    /// The workers asked to help with that batch that have neither left it nor been called off.
    /// Kept here, not in the batch: a worker counts itself out after its last look at the batch,
    /// which may be gone the moment it does.
    helping: AtomicUsize,
}

/// One batch, on its caller's stack: tasks `0..n`, claimed off `next` by every thread on it.
struct Batch<'a> {
    task: &'a (dyn Fn(usize, usize) + Sync),
    n: usize,
    next: AtomicUsize,
    /// What its tasks took the threads on it, and the longest of them, in nanoseconds.
    work: AtomicU64,
    longest: AtomicU64,
    /// The first panic a task ended in.
    panic: Mutex<Option<Box<dyn Any + Send>>>,
    /// Who to wake once the last helper has left.
    caller: Thread,
}

impl Batch<'_> {
    /// Claim and run tasks, as worker `worker`, until none is left.
    fn run(&self, worker: usize) {
        let mut timed = Timed::start();
        let ran = catch_unwind(AssertUnwindSafe(|| {
            loop {
                let i = self.next.fetch_add(1, Ordering::Relaxed);
                if i >= self.n {
                    break;
                }
                (self.task)(i, worker);
                timed.task_done();
            }
        }));
        if let Err(panic) = ran {
            // Nobody starts another task of it.
            self.next.store(self.n, Ordering::Relaxed);
            self.panic.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(panic);
        }
        self.work.fetch_add(timed.work.as_nanos() as u64, Ordering::Relaxed);
        self.longest.fetch_max(timed.longest.as_nanos() as u64, Ordering::Relaxed);
    }
}

/// What one thread's tasks of a batch took, one clock reading a task.
struct Timed {
    last: Instant,
    work: Duration,
    longest: Duration,
}

impl Timed {
    fn start() -> Timed {
        Timed { last: Instant::now(), work: Duration::ZERO, longest: Duration::ZERO }
    }

    /// The task started when the one before it was done (or at the start) is done now.
    fn task_done(&mut self) {
        let now = Instant::now();
        let took = now - self.last;
        self.last = now;
        self.work += took;
        self.longest = self.longest.max(took);
    }
}

impl Pool {
    /// A pool of `threads` threads (at least one), the one that runs a batch among them: so
    /// `threads - 1` workers, started now and asleep until a batch warrants them.
    pub fn new(threads: usize) -> std::io::Result<Pool> {
        Pool::with_grain(threads, GRAIN)
    }

    /// [`Pool::new`], waking a worker for every `grain` of work a batch is expected to leave for
    /// others rather than every [`GRAIN`]; with none, every batch gets all the workers it has
    /// tasks for.
    pub fn with_grain(threads: usize, grain: Duration) -> std::io::Result<Pool> {
        let shared = Arc::new(Shared::default());
        let mut pool = Pool { workers: Vec::new(), shared: shared.clone(), grain: grain.as_nanos() as u64 };
        for index in 1..threads.max(1) {
            let seat = Arc::new(Seat { batch: AtomicPtr::new(std::ptr::null_mut()), stop: AtomicBool::new(false) });
            let (theirs, shared) = (seat.clone(), shared.clone());
            // A worker that cannot start ends the ones before it (`Drop`).
            let thread =
                thread::Builder::new().name(format!("worker-{index}")).spawn(move || work(&theirs, &shared, index))?;
            pool.workers.push(Worker { seat, thread: Some(thread) });
        }
        Ok(pool)
    }

    /// The threads a batch can run on: the workers and the calling thread.
    pub fn threads(&self) -> usize {
        self.workers.len() + 1
    }

    /// Run `task(index, worker)` once for every index below `n`, on the calling thread (worker
    /// 0) and as many of the pool's workers (1 and up) as `site`'s tasks warrant (see the module
    /// docs), returning once all are done. A task's panic is this call's.
    pub fn each(&self, site: &Site, n: usize, task: impl Fn(usize, usize) + Sync) -> Ran {
        if n == 0 {
            return Ran::default();
        }
        let helpers = self.helpers(site, n);
        let free = || self.shared.busy.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok();
        let ran = if helpers == 0 || !free() {
            let mut timed = Timed::start();
            for i in 0..n {
                task(i, 0);
                timed.task_done();
            }
            Ran { helpers: 0, work: timed.work, longest: timed.longest }
        } else {
            self.helped(helpers, n, &task)
        };
        site.measured(n, &ran);
        ran
    }

    /// `work(item)` for every item, as [`Pool::each`] runs tasks: the results in the items' order.
    pub fn map<T: Send, R: Send>(&self, site: &Site, items: Vec<T>, work: impl Fn(T) -> R + Sync) -> Vec<R> {
        enum Slot<T, R> {
            Item(T),
            Taken,
            Done(R),
        }
        // Each task takes its own slot only: the locks are never waited for.
        let slots: Vec<Mutex<Slot<T, R>>> = items.into_iter().map(|item| Mutex::new(Slot::Item(item))).collect();
        self.each(site, slots.len(), |i, _| {
            let mut slot = slots[i].lock().expect("a task's own slot");
            let Slot::Item(item) = std::mem::replace(&mut *slot, Slot::Taken) else { unreachable!("claimed once") };
            *slot = Slot::Done(work(item));
        });
        slots
            .into_iter()
            .map(|slot| match slot.into_inner().expect("its task returned") {
                Slot::Done(result) => result,
                _ => unreachable!("every task ran"),
            })
            .collect()
    }

    /// The workers to wake for a batch of `n` of `site`'s tasks.
    fn helpers(&self, site: &Site, n: usize) -> usize {
        let most = (n - 1).min(self.workers.len());
        if most == 0 || self.grain == 0 {
            return most;
        }
        most.min((site.spare(n) / self.grain) as usize)
    }

    /// Run a batch with `helpers` workers woken for it (the pool is this batch's: `Shared::busy`).
    fn helped(&self, helpers: usize, n: usize, task: &(dyn Fn(usize, usize) + Sync)) -> Ran {
        let batch = Batch {
            task,
            n,
            next: AtomicUsize::new(0),
            work: AtomicU64::new(0),
            longest: AtomicU64::new(0),
            panic: Mutex::new(None),
            caller: thread::current(),
        };
        // The workers see the batch through this pointer, its lifetime erased: sound because this
        // function does not return (nor unwind: `Batch::run` catches a task's panic) before every
        // worker given it has counted itself out of `helping` after its last use of it, or had
        // it taken back from its seat unseen.
        let asked = (&raw const batch).cast::<Batch<'static>>().cast_mut();
        self.shared.helping.store(helpers, Ordering::Release);
        for worker in &self.workers[..helpers] {
            worker.seat.batch.store(asked, Ordering::Release);
            worker.thread.as_ref().expect("joined only when dropped").thread().unpark();
        }
        batch.run(0);
        // Every task is claimed (or the batch stopped on a panic). A worker still asleep, or not
        // yet at its seat, has nothing left to do here and is not waited for; one that took the
        // batch is running the last task it claimed, at most.
        for worker in &self.workers[..helpers] {
            let unseen =
                worker.seat.batch.compare_exchange(asked, std::ptr::null_mut(), Ordering::AcqRel, Ordering::Relaxed);
            if unseen.is_ok() {
                self.shared.helping.fetch_sub(1, Ordering::Release);
            }
        }
        while self.shared.helping.load(Ordering::Acquire) != 0 {
            thread::park();
        }
        self.shared.busy.store(false, Ordering::Release);
        let Batch { work, longest, panic, .. } = batch;
        if let Some(panic) = panic.into_inner().unwrap_or_else(|e| e.into_inner()) {
            resume_unwind(panic);
        }
        Ran {
            helpers,
            work: Duration::from_nanos(work.into_inner()),
            longest: Duration::from_nanos(longest.into_inner()),
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        for worker in &self.workers {
            worker.seat.stop.store(true, Ordering::Release);
            worker.thread.as_ref().expect("joined once").thread().unpark();
        }
        for worker in &mut self.workers {
            // A worker catches its tasks' panics: it ends by returning.
            worker.thread.take().expect("joined once").join().expect("a worker ended by itself");
        }
    }
}

/// A worker's life: asleep until it is given a batch (or told to stop), then on that batch until
/// its tasks are all claimed.
fn work(seat: &Seat, shared: &Shared, index: usize) {
    loop {
        let asked = seat.batch.swap(std::ptr::null_mut(), Ordering::AcqRel);
        if asked.is_null() {
            if seat.stop.load(Ordering::Acquire) {
                return;
            }
            // Woken by a token left before this parks, too: nothing asked is slept through.
            thread::park();
            continue;
        }
        // SAFETY: the batch was in this worker's seat, so its caller counted this worker into
        // `helping` and waits (`Pool::helped`) until it is counted out, below, with the batch
        // alive on its stack; a batch taken back by its caller is never seen here (the seat held
        // null).
        let caller = {
            let batch = unsafe { &*asked };
            batch.run(index);
            batch.caller.clone()
        };
        // The batch may be gone from here on.
        if shared.helping.fetch_sub(1, Ordering::AcqRel) == 1 {
            caller.unpark();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::atomic::AtomicU32;
    use std::thread::ThreadId;

    use super::*;

    /// A pool that gives every batch all the workers it has tasks for.
    fn eager(threads: usize) -> Pool {
        Pool::with_grain(threads, Duration::ZERO).expect("worker threads")
    }

    #[test]
    fn results_are_those_of_running_in_order_whatever_the_threads() {
        let work = |i: u64| (0..i % 97).fold(i, |hash, round| hash.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ round);
        for threads in [1, 2, 3, 8] {
            let (pool, site) = (eager(threads), Site::new());
            for n in [0, 1, 2, 3, 7, 64, 1000] {
                let items: Vec<u64> = (0..n).collect();
                let serial: Vec<u64> = items.iter().map(|&i| work(i)).collect();
                assert_eq!(pool.map(&site, items, work), serial, "{n} items on {threads} threads");
            }
        }
    }

    #[test]
    fn every_task_runs_exactly_once() {
        let (pool, site) = (eager(6), Site::new());
        for n in [1, 5, 6, 7, 500] {
            let runs: Vec<AtomicU32> = (0..n).map(|_| AtomicU32::new(0)).collect();
            let ran = pool.each(&site, n, |i, worker| {
                assert!(worker < pool.threads());
                runs[i].fetch_add(1, Ordering::Relaxed);
            });
            assert_eq!(ran.helpers, (n - 1).min(5));
            assert!(runs.iter().all(|r| r.load(Ordering::Relaxed) == 1), "{n} tasks");
        }
    }

    /// Thousands of batches run on the same few threads: the caller and the pool's workers, made
    /// with it.
    #[test]
    fn no_thread_is_made_for_a_batch() {
        let (pool, site) = (eager(4), Site::new());
        let seen: Mutex<HashSet<ThreadId>> = Mutex::new(HashSet::new());
        let by_worker: Vec<Mutex<Option<ThreadId>>> = (0..pool.threads()).map(|_| Mutex::new(None)).collect();
        for _ in 0..5000 {
            pool.each(&site, 16, |_, worker| {
                let me = thread::current().id();
                seen.lock().unwrap().insert(me);
                assert_eq!(*by_worker[worker].lock().unwrap().get_or_insert(me), me, "a worker is one thread");
                std::hint::spin_loop();
            });
        }
        let seen = seen.into_inner().unwrap();
        assert!(seen.contains(&thread::current().id()), "the calling thread takes part");
        assert!(seen.len() <= pool.threads(), "{} threads ran tasks of a pool of {}", seen.len(), pool.threads());
    }

    #[test]
    fn a_batch_of_one_and_small_work_wake_nobody() {
        let (pool, site) = (Pool::new(4).expect("worker threads"), Site::new());
        let caller = thread::current().id();
        let mine = |_: usize, worker: usize| {
            assert_eq!((worker, thread::current().id()), (0, caller), "run by the calling thread");
        };
        // Tasks of no cost: never worth a worker, however many.
        for _ in 0..200 {
            assert_eq!(pool.each(&site, 64, mine).helpers, 0);
        }
        // One task, however long.
        let slow = Site::new();
        for _ in 0..3 {
            let ran = pool.each(&slow, 1, |i, worker| {
                mine(i, worker);
                thread::sleep(GRAIN * 5);
            });
            assert_eq!(ran.helpers, 0);
        }
        assert!(slow.cost() >= GRAIN * 5);
    }

    /// A site whose batches have been measured so: `cost` a task, `longest` the longest of one.
    fn site(cost: Duration, longest: Duration) -> Site {
        Site { cost: AtomicU64::new(cost.as_nanos() as u64), longest: AtomicU64::new(longest.as_nanos() as u64) }
    }

    /// A worker is woken for every grain of work a batch is expected to leave beside its longest
    /// task, at most one a task beyond the caller's, and never more than the pool has.
    #[test]
    fn helpers_are_what_the_work_beside_the_longest_task_warrants() {
        let pool = Pool::new(8).expect("worker threads");
        let helpers = |cost: Duration, longest: Duration, n: usize| pool.helpers(&site(cost, longest), n);
        // Even tasks, a grain each.
        assert_eq!(helpers(GRAIN, GRAIN, 4), 3, "a thread a task");
        assert_eq!(helpers(GRAIN, GRAIN, 2), 1);
        assert_eq!(helpers(GRAIN, GRAIN, 100), 7, "never more than the pool has");
        // Even tasks, a tenth of a grain each: a worker for every ten beside the caller's.
        assert_eq!(helpers(GRAIN / 10, GRAIN / 10, 10), 0);
        assert_eq!(helpers(GRAIN / 10, GRAIN / 10, 11), 1);
        assert_eq!(helpers(GRAIN / 10, GRAIN / 10, 45), 4);
        // One long task beside light ones (a busy place beside quiet ones): the caller runs the long
        // one in the time anyone would, and the rest is not worth a wake.
        assert_eq!(helpers(GRAIN * 2, GRAIN * 6, 4), 2);
        assert_eq!(helpers(GRAIN, GRAIN * 3, 4), 1);
        assert_eq!(helpers(GRAIN, GRAIN * 4, 4), 0);
        // Not measured yet: the first batch runs on its caller, which measures it.
        assert_eq!(pool.helpers(&Site::new(), 64), 0);
        // A pool of one thread has nobody to wake, and a grain of nothing wakes everybody.
        assert_eq!(Pool::new(1).expect("no thread to start").helpers(&site(GRAIN, GRAIN), 64), 0);
        assert_eq!(eager(4).helpers(&Site::new(), 64), 3);
    }

    /// Every batch is measured, wherever it ran, and the estimate follows the work up and down.
    #[test]
    fn a_site_follows_what_its_tasks_cost() {
        let (pool, site) = (Pool::new(8).expect("worker threads"), Site::new());
        // The third task of four is the long one.
        let task = |i: usize, _: usize| thread::sleep(if i == 2 { GRAIN * 8 } else { GRAIN * 2 });
        assert_eq!(pool.each(&site, 4, task).helpers, 0, "not measured yet");
        assert!(site.cost() >= GRAIN * 3 && site.longest() >= GRAIN * 8, "{site:?}");
        let ran = pool.each(&site, 4, task);
        assert!(ran.helpers >= 1, "{ran:?}: at least six grains beside the longest task");
        assert!(ran.work >= GRAIN * 14 && ran.longest >= GRAIN * 8 && ran.longest < ran.work, "{ran:?}");
        // The work gets light: the estimate follows it down, and the workers are left asleep.
        let mut last = usize::MAX;
        for _ in 0..100 {
            last = pool.each(&site, 4, |_, _| {}).helpers;
        }
        assert_eq!(last, 0);
        assert!(site.cost() < GRAIN / 10, "{site:?}");
    }

    #[test]
    fn a_task_s_panic_is_the_caller_s_and_the_pool_goes_on() {
        let (pool, site) = (eager(4), Site::new());
        for culprit in [0, 3, 199] {
            let started = AtomicUsize::new(0);
            let caught = catch_unwind(AssertUnwindSafe(|| {
                pool.each(&site, 200, |i, _| {
                    started.fetch_add(1, Ordering::Relaxed);
                    if i == culprit {
                        panic!("task {i} failed");
                    }
                })
            }));
            let panic = caught.expect_err("the panic propagates");
            assert_eq!(
                panic.downcast_ref::<String>().map(String::as_str),
                Some(format!("task {culprit} failed").as_str())
            );
            assert!(started.load(Ordering::Relaxed) <= 200);
        }
        // Alone on the calling thread too.
        let alone = Pool::new(1).expect("no thread to start");
        assert!(catch_unwind(AssertUnwindSafe(|| alone.each(&site, 3, |_, _| panic!("alone")))).is_err());
        // The pool still runs batches, with all its workers.
        let items: Vec<usize> = (0..100).collect();
        assert_eq!(pool.map(&site, items.clone(), |i| i * 2), items.iter().map(|i| i * 2).collect::<Vec<_>>());
        assert_eq!(pool.each(&site, 100, |_, _| {}).helpers, 3);
    }

    /// A batch run from inside a task, or from another thread while one is running, has no
    /// workers to wait for: it runs on its caller, and nothing deadlocks.
    #[test]
    fn a_batch_inside_a_batch_runs_on_its_caller() {
        let (pool, site, inner) = (eager(4), Site::new(), Site::new());
        let total = AtomicUsize::new(0);
        pool.each(&site, 8, |_, _| {
            let ran = pool.each(&inner, 8, |_, worker| {
                assert_eq!(worker, 0);
                total.fetch_add(1, Ordering::Relaxed);
            });
            assert_eq!(ran.helpers, 0);
        });
        assert_eq!(total.load(Ordering::Relaxed), 64);
    }

    /// A worker that never comes to a batch (the machine does not run it) is not waited for: the
    /// caller does the work and calls it off.
    #[test]
    fn a_worker_that_does_not_come_is_called_off() {
        let (pool, site) = (eager(3), Site::new());
        for _ in 0..2000 {
            // Tasks so short that the caller is often done before a worker wakes.
            let ran = pool.each(&site, 2, |_, _| {});
            assert_eq!(ran.helpers, 2.min(pool.threads() - 1).min(1));
            assert_eq!(pool.shared.helping.load(Ordering::Relaxed), 0);
            assert!(!pool.shared.busy.load(Ordering::Relaxed));
        }
    }
}
