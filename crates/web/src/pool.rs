//! Work off the page's thread: a pool of workers, each running the page's own client, that do
//! jobs of the kinds the client registers ([`register`]) and hand back their answers as
//! transferables, moved rather than copied.
//!
//! **One worker script.** Every pool runs the same module worker (`pool.js`, made a blob by the
//! page: no file of the game's to ship or keep in step). The page hands each worker the client it
//! runs (its JS, named on the page's `<html data-client-js>`, and its compiled module) and the
//! data parts it installed (`data-data-parts`), so the two never differ; the worker loads them
//! and says it is ready. A job is a registered kind ([`Work`]) and its input: bytes moved over,
//! or a URL the worker fetches itself (so the bytes never cross the page), and, for a worker that
//! does not hold what a job builds on yet, bytes it starts from ([`Affinity`]). The answer comes
//! back as parts (the buffers among them moved), with how long the work took there.
//!
//! **The policy** ([`Pool`]) is plain Rust, the same everywhere and tested natively:
//!
//! - **Sized for the device** ([`Bounds::size`]): half the cores, no more than the device's memory
//!   has a share for per worker (each holds a whole client of its own), at least one.
//! - **Workers come and go**: started only for work no running worker is free to take (up to the
//!   bound), or kept warm ([`Pool::to_start`]); let go once idle a while with nothing waiting,
//!   giving their memory back ([`Pool::idle`]), but those kept warm. In an eager pool, with none
//!   idle, a job goes to a worker still starting, which fetches its input while it loads the client.
//! - **Priorities**: the next job is the one of least priority, then the one asked first; a job
//!   waiting can be moved ([`Pool::prioritise`]: by its distance to the camera as it moves) or
//!   cancelled ([`Pool::cancel`]; one running finishes, and its answer is dropped).
//! - **Back-pressure**: what may start is bounded by the caller's room ([`Pool::assign`]), so
//!   answers not taken yet hold their slots and a slow page is not buried in them.
//! - **Affinity**: a job that builds on something a worker keeps between jobs (a map made whole)
//!   goes to a worker holding it if one is free, and a worker that does not is said to be
//!   `fresh`, to be handed what the job starts from.
//! - **Crashes**: a worker that dies (an error it did not answer, a trap in the module) is let go
//!   and started again; the job it had is tried again once on another, then answered as failed.
//!   After [`CRASHES`] in a row with nothing done between, the pool gives up: what is left is
//!   handed back to be done on the page ([`Pool::disband`]).
//!
//! **Replays.** A pool decides only *when* an answer is had, never what it is. Whoever takes
//! answers taps the journal there (`journal::tap`: whether it is had), so a headless client
//! replaying a browser's journal takes each where the browser did, doing the work itself.
//!
//! The browser's glue (`Workers`, wasm32) holds a `Pool` of real workers and calls each job's
//! continuation with its outcome; a page where workers cannot be had says so once and turns the
//! pool off: callers do the work themselves.


/// The memory taken for a browser that does not say how much the device has, GB.
pub const UNSAID_GB: f64 = 4.0;

/// Crashes in a row (no job done between) after which a pool gives up on workers.
pub const CRASHES: u32 = 3;

/// How often a job is handed to a worker before a crash is taken as its own fault.
pub const TRIES: u32 = 2;

/// How many workers a pool runs at most.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// However much the device has.
    pub most: usize,
    /// GB of the device's memory (`navigator.deviceMemory`) each worker takes a share of: each
    /// holds a whole client, so a device with little memory runs fewer.
    pub gb_each: f64,
}

impl Bounds {
    /// How many workers to run on a device with `cores` cores (`navigator.hardwareConcurrency`)
    /// and `memory` GB (`navigator.deviceMemory`, if the browser says; [`UNSAID_GB`] if not): half
    /// the cores, leaving the page and the browser theirs, no more than the memory has a share
    /// ([`Bounds::gb_each`]) for, at least one, at most [`Bounds::most`].
    pub fn size(&self, cores: f64, memory: Option<f64>) -> usize {
        let by_cores = (cores.max(0.0) / 2.0) as usize;
        let by_memory = (memory.filter(|gb| *gb > 0.0).unwrap_or(UNSAID_GB) / self.gb_each.max(1e-3)) as usize;
        by_cores.min(by_memory).clamp(1, self.most.max(1))
    }
}

/// What a job builds on, kept by a worker between jobs (a map made whole, say): a tag naming it.
pub type Affinity = u64;

/// A job asked of a pool: its key, what it carries (`J`), and where it stands in line.
#[derive(Debug)]
pub struct Task<J> {
    pub key: String,
    pub job: J,
    priority: f64,
    /// When it was asked (or last moved): the order among jobs of the same priority.
    order: u64,
    affinity: Option<Affinity>,
    tries: u32,
    cancelled: bool,
}

impl<J> Task<J> {
    /// Whether it was cancelled while running: its answer is dropped.
    pub fn cancelled(&self) -> bool {
        self.cancelled
    }

    pub fn priority(&self) -> f64 {
        self.priority
    }
}

/// A worker starts once, then alternates between waiting and one job.
#[derive(Debug)]
enum State<J> {
    Starting,
    Idle { since: f64 },
    Busy(Task<J>),
}

#[derive(Debug)]
struct Hand<W, J> {
    id: u32,
    worker: W,
    state: State<J>,
    /// What it last built on.
    affinity: Option<Affinity>,
}

/// A job handed to a worker ([`Pool::assign`]): `fresh` when the worker does not hold what the job
/// builds on (its affinity), so it is handed what the job starts from.
pub struct Assigned<'a, W, J> {
    pub id: u32,
    pub worker: &'a W,
    pub task: &'a Task<J>,
    pub fresh: bool,
}

/// What became of a worker that died ([`Pool::crashed`]).
#[derive(Debug)]
pub struct Crash<J> {
    /// The job it had, if it was tried [`TRIES`] times: answered as failed. (One tried fewer is
    /// back in line.)
    pub failed: Option<Task<J>>,
    /// The pool gave up on workers ([`CRASHES`] in a row): [`Pool::disband`] it.
    pub off: bool,
}

/// The jobs asked and the workers doing them (`W`, a worker's handle; `J`, what a job carries).
#[derive(Debug)]
pub struct Pool<W, J> {
    queue: Vec<Task<J>>,
    /// The workers, the oldest first.
    hands: Vec<Hand<W, J>>,
    asked: u64,
    started: u32,
    crashes: u32,
    /// Whether a worker still starting takes a job when none is idle ([`Pool::eager`]).
    eager: bool,
}

impl<W, J> Default for Pool<W, J> {
    fn default() -> Self {
        Pool { queue: Vec::new(), hands: Vec::new(), asked: 0, started: 0, crashes: 0, eager: false }
    }
}

impl<W, J> Pool<W, J> {
    /// A pool whose workers take a job while still starting when none is idle: for jobs whose
    /// input the worker fetches itself, which it then does while it loads the client. (In any
    /// other a job waits for the first worker ready, which may not be the one started for it.)
    pub fn eager() -> Self {
        Pool { eager: true, ..Pool::default() }
    }

    /// Whether `key` waits or runs (and is not cancelled).
    pub fn has(&self, key: &str) -> bool {
        self.queue.iter().any(|t| t.key == key) || self.running().any(|t| t.key == key && !t.cancelled)
    }

    fn running(&self) -> impl Iterator<Item = &Task<J>> {
        self.hands.iter().filter_map(|h| match &h.state {
            State::Busy(task) => Some(task),
            _ => None,
        })
    }

    /// Ask for `job` under `key`, at `priority` (less goes first; ties in the order asked),
    /// building on `affinity`: whether it is new (a key waiting or running is not asked twice).
    pub fn ask(&mut self, key: &str, job: J, priority: f64, affinity: Option<Affinity>) -> bool {
        if self.has(key) {
            return false;
        }
        self.asked += 1;
        let order = self.asked;
        self.queue.push(Task { key: key.to_owned(), job, priority, order, affinity, tries: 0, cancelled: false });
        true
    }

    /// Move `key`, if it waits, to `priority`: in line behind those of that priority waiting.
    /// Whether it waits.
    pub fn prioritise(&mut self, key: &str, priority: f64) -> bool {
        let Some(task) = self.queue.iter_mut().find(|t| t.key == key) else { return false };
        if task.priority != priority {
            self.asked += 1;
            task.priority = priority;
            task.order = self.asked;
        }
        true
    }

    /// Cancel `key`: waiting, it is taken out of line (and handed back); running, it finishes and
    /// its answer is dropped ([`Task::cancelled`]).
    pub fn cancel(&mut self, key: &str) -> Option<Task<J>> {
        self.cancel_where(|k| k == key).pop()
    }

    /// Cancel every job whose key `which` says (see [`Pool::cancel`]): those taken out of line.
    pub fn cancel_where(&mut self, which: impl Fn(&str) -> bool) -> Vec<Task<J>> {
        for hand in &mut self.hands {
            if let State::Busy(task) = &mut hand.state
                && which(&task.key)
            {
                task.cancelled = true;
            }
        }
        let (gone, kept) = std::mem::take(&mut self.queue).into_iter().partition(|t| which(&t.key));
        self.queue = kept;
        gone
    }

    /// How many wait.
    pub fn waiting(&self) -> usize {
        self.queue.len()
    }

    /// How many run.
    pub fn busy(&self) -> usize {
        self.running().count()
    }

    /// How many workers there are (starting, idle or busy).
    pub fn workers(&self) -> usize {
        self.hands.len()
    }

    /// Ready workers with nothing to do once what waits is handed out: what a caller feeding the
    /// pool only when there is room may hand it now.
    pub fn free(&self) -> usize {
        let idle = self.hands.iter().filter(|h| matches!(h.state, State::Idle { .. })).count();
        idle.saturating_sub(self.queue.len())
    }

    /// How many more workers to start, with at most `bound` running and `warm` kept however long
    /// they idle: as many as there is work waiting that no worker (running or starting) is free
    /// to take, and the warm ones.
    pub fn to_start(&self, bound: usize, warm: usize) -> usize {
        let free = self.hands.iter().filter(|h| !matches!(h.state, State::Busy(_))).count();
        let wanted = self.queue.len().saturating_sub(free).max(warm.saturating_sub(self.hands.len()));
        wanted.min(bound.saturating_sub(self.hands.len()))
    }

    /// Start a worker (`start`, given the id it is known by from now on), unless it fails.
    pub fn hire<E>(&mut self, start: impl FnOnce(u32) -> Result<W, E>) -> Result<u32, E> {
        let id = self.started + 1;
        let worker = start(id)?;
        self.started = id;
        self.hands.push(Hand { id, worker, state: State::Starting, affinity: None });
        Ok(id)
    }

    /// Worker `id` takes work from `now` (page clock, ms).
    pub fn ready(&mut self, id: u32, now: f64) {
        if let Some(hand) = self.hands.iter_mut().find(|h| h.id == id)
            && matches!(hand.state, State::Starting)
        {
            hand.state = State::Idle { since: now };
        }
    }

    /// Hand out what waits, at most `room` jobs: the least priority first (then the first
    /// asked), each to an idle worker holding what it builds on if there is one, else to the
    /// oldest idle one; with none idle, in an eager pool ([`Pool::eager`]), to a worker still starting (it takes the job on once it
    /// has loaded the client, its input fetched meanwhile). What each worker was handed is to be
    /// posted to it now.
    pub fn assign(&mut self, room: usize) -> Vec<Assigned<'_, W, J>> {
        let mut handed: Vec<(usize, bool)> = Vec::new();
        while handed.len() < room {
            let state = |i: usize| &self.hands[i].state;
            let mut idle: Vec<usize> = (0..self.hands.len()).filter(|&i| matches!(state(i), State::Idle { .. })).collect();
            if idle.is_empty() && self.eager {
                idle = (0..self.hands.len()).filter(|&i| matches!(state(i), State::Starting)).collect();
            }
            let Some(&oldest) = idle.first() else { break };
            let Some(next) = (0..self.queue.len()).min_by(|&a, &b| {
                let (a, b) = (&self.queue[a], &self.queue[b]);
                a.priority.total_cmp(&b.priority).then(a.order.cmp(&b.order))
            }) else {
                break;
            };
            let mut task = self.queue.remove(next);
            let affinity = task.affinity;
            let at = idle
                .iter()
                .copied()
                .find(|&i| affinity.is_some() && self.hands[i].affinity == affinity)
                .unwrap_or(oldest);
            let hand = &mut self.hands[at];
            let fresh = affinity.is_some() && hand.affinity != affinity;
            hand.affinity = affinity.or(hand.affinity);
            task.tries += 1;
            hand.state = State::Busy(task);
            handed.push((at, fresh));
        }
        handed
            .into_iter()
            .filter_map(|(at, fresh)| {
                let hand = &self.hands[at];
                match &hand.state {
                    State::Busy(task) => Some(Assigned { id: hand.id, worker: &hand.worker, task, fresh }),
                    _ => None,
                }
            })
            .collect()
    }

    /// Worker `id` answered at `now`: the job it did, if it had one (its answer dropped if
    /// [`Task::cancelled`]). A job done ends a run of crashes.
    pub fn finished(&mut self, id: u32, now: f64) -> Option<Task<J>> {
        let hand = self.hands.iter_mut().find(|h| h.id == id)?;
        if !matches!(hand.state, State::Busy(_)) {
            return None;
        }
        let State::Busy(task) = std::mem::replace(&mut hand.state, State::Idle { since: now }) else {
            unreachable!("checked above")
        };
        self.crashes = 0;
        Some(task)
    }

    /// Worker `id` died: it is let go (its handle handed back, to be terminated), and the job it
    /// had is tried again on another, unless it has been tried [`TRIES`] times.
    pub fn crashed(&mut self, id: u32) -> (Option<W>, Crash<J>) {
        let Some(at) = self.hands.iter().position(|h| h.id == id) else {
            return (None, Crash { failed: None, off: false });
        };
        let hand = self.hands.remove(at);
        self.crashes += 1;
        let failed = match hand.state {
            State::Busy(task) if task.tries >= TRIES || task.cancelled => Some(task),
            State::Busy(task) => {
                self.queue.push(task);
                None
            }
            _ => None,
        };
        (Some(hand.worker), Crash { failed, off: self.crashes >= CRASHES })
    }

    /// The workers idle for over `idle_ms` at `now` with nothing waiting, taken out of the pool
    /// (to be let go), but `warm` of them, which are kept however long they idle.
    pub fn idle(&mut self, now: f64, idle_ms: f64, warm: usize) -> Vec<W> {
        if !self.queue.is_empty() {
            return Vec::new();
        }
        let mut gone = Vec::new();
        let mut stay = Vec::new();
        for hand in std::mem::take(&mut self.hands) {
            match hand.state {
                State::Idle { since } if now - since > idle_ms => gone.push(hand),
                _ => stay.push(hand),
            }
        }
        while stay.len() < warm
            && let Some(hand) = gone.pop()
        {
            stay.push(hand);
        }
        stay.sort_by_key(|h| h.id);
        self.hands = stay;
        gone.into_iter().map(|h| h.worker).collect()
    }

    /// Every worker taken out (to be let go), and every job, running or waiting, handed back in
    /// the order it would have gone (to be done elsewhere: the page).
    pub fn disband(&mut self) -> (Vec<W>, Vec<Task<J>>) {
        let mut tasks: Vec<Task<J>> = std::mem::take(&mut self.queue);
        let mut workers = Vec::new();
        for hand in std::mem::take(&mut self.hands) {
            if let State::Busy(task) = hand.state
                && !task.cancelled
            {
                tasks.push(task);
            }
            workers.push(hand.worker);
        }
        tasks.sort_by(|a, b| a.priority.total_cmp(&b.priority).then(a.order.cmp(&b.order)));
        (workers, tasks)
    }
}

/// The work of a kind, as a worker does it: its input (bytes moved over, or fetched there) and,
/// for a worker that did not hold what it builds on, what it starts from; its answer.
pub type Work = fn(&[u8], Option<&[u8]>) -> Result<Answer, String>;

/// What a job answers: bytes, or parts made ready for the page to take over as they are (the
/// buffers among them moved; wasm32 only).
pub enum Answer {
    Bytes(Vec<u8>),
    #[cfg(target_arch = "wasm32")]
    Parts(js_sys::Array),
}

thread_local! {
    static KINDS: std::cell::RefCell<Vec<(&'static str, Work)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Register the work of `kind`, which the client's workers do when asked: on the page and in
/// every worker alike (the module's start, which every instance runs).
pub fn register(kind: &'static str, work: Work) {
    KINDS.with_borrow_mut(|kinds| {
        kinds.retain(|(k, _)| *k != kind);
        kinds.push((kind, work));
    });
}

/// Do the work of `kind` here and now (what a worker does; a page or a headless client doing it
/// itself too).
pub fn work(kind: &str, input: &[u8], extra: Option<&[u8]>) -> Result<Answer, String> {
    let work = KINDS.with_borrow(|kinds| kinds.iter().find(|(k, _)| *k == kind).map(|(_, w)| *w));
    work.ok_or_else(|| format!("no work of kind `{kind}` is registered"))?(input, extra)
}

/// In a worker (`pool.js`): do a job, its answer as parts to post back.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn integra_work(kind: &str, input: &[u8], extra: Option<Vec<u8>>) -> Result<js_sys::Array, wasm_bindgen::JsValue> {
    match work(kind, input, extra.as_deref()) {
        Ok(Answer::Bytes(bytes)) => Ok(js_sys::Array::of1(&js_sys::Uint8Array::from(bytes.as_slice()).buffer())),
        Ok(Answer::Parts(parts)) => Ok(parts),
        Err(why) => Err(why.into()),
    }
}

/// In a worker (`pool.js`): install the game's data the page installed, before any job.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn integra_work_data(parts: Vec<js_sys::Uint8Array>) -> Result<(), wasm_bindgen::JsValue> {
    let parts = parts.iter().map(js_sys::Uint8Array::to_vec).collect();
    integra_data::install(parts).map(drop).map_err(|why| wasm_bindgen::JsValue::from_str(&why))
}

#[cfg(target_arch = "wasm32")]
pub use browser::{Input, Message, Outcome, Workers, absolute};

#[cfg(target_arch = "wasm32")]
mod browser {
    use std::cell::RefCell;
    use std::rc::{Rc, Weak};

    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::Closure;

    use super::{Affinity, Bounds, Pool, Task};

    /// The worker script every pool runs.
    const SCRIPT: &str = include_str!("pool.js");

    /// What a job hands its worker.
    pub struct Message {
        /// The registered kind of work ([`super::register`]).
        pub kind: &'static str,
        pub input: Input,
        /// What a worker that does not hold the job's affinity starts from.
        pub extra: Option<Rc<Vec<u8>>>,
    }

    pub enum Input {
        /// Bytes, moved over.
        Bytes(Vec<u8>),
        /// A URL the worker fetches (at high priority) for its input.
        Fetch(String),
    }

    /// What became of a job.
    pub enum Outcome {
        /// Done: its parts (a `Bytes` answer is one buffer) and how long it took the worker, ms.
        Done { parts: js_sys::Array, ms: f64 },
        /// It failed there (or its worker died on it).
        Failed(String),
        /// Its URL could not be fetched (`answered`: the server said why; else not reached).
        Unfetched { why: String, answered: bool },
        /// No worker can do it (none can be had): to be done on the page.
        Lost,
    }

    struct Job {
        message: Message,
        then: Box<dyn FnOnce(Outcome)>,
    }

    struct Hand {
        worker: web_sys::Worker,
        _on_message: Closure<dyn FnMut(web_sys::MessageEvent)>,
        _on_error: Closure<dyn FnMut(web_sys::Event)>,
    }

    impl Drop for Hand {
        fn drop(&mut self) {
            self.worker.terminate();
        }
    }

    struct Inner {
        name: &'static str,
        pool: Pool<Hand, Job>,
        bounds: Bounds,
        bound: Option<usize>,
        idle_ms: f64,
        warm: usize,
        /// Keep every worker however long it idles ([`Workers::hold`]).
        held: bool,
        /// No worker can be had: said once, and callers do the work themselves.
        off: bool,
    }

    /// A pool of the page's workers (see the module's docs), cheap to clone.
    #[derive(Clone)]
    pub struct Workers(Rc<RefCell<Inner>>);

    fn now() -> f64 {
        web_sys::window().and_then(|w| w.performance()).map_or(0.0, |p| p.now())
    }

    /// The script's blob URL, made once.
    fn script() -> Result<String, String> {
        thread_local! { static URL: RefCell<Option<String>> = const { RefCell::new(None) }; }
        if let Some(url) = URL.with_borrow(Clone::clone) {
            return Ok(url);
        }
        let parts = js_sys::Array::of1(&SCRIPT.into());
        let options = web_sys::BlobPropertyBag::new();
        options.set_type("text/javascript");
        let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).map_err(|e| format!("{e:?}"))?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(|e| format!("{e:?}"))?;
        URL.with_borrow_mut(|u| *u = Some(url.clone()));
        Ok(url)
    }

    /// `path` resolved against the page (a worker from a blob has no base of its own).
    pub fn absolute(path: &str) -> String {
        let base = web_sys::window().and_then(|w| w.document()).and_then(|d| d.base_uri().ok().flatten());
        base.and_then(|base| web_sys::Url::new_with_base(path, &base).ok()).map_or_else(|| path.to_owned(), |url| url.href())
    }

    impl Workers {
        /// A pool named `name` (in what it says), as many workers as `bounds` gives this device,
        /// each let go once idle `idle_ms` with nothing waiting.
        pub fn new(name: &'static str, bounds: Bounds, idle_ms: f64) -> Workers {
            Workers(Rc::new(RefCell::new(Inner {
                name,
                pool: Pool::default(),
                bounds,
                bound: None,
                idle_ms,
                warm: 0,
                held: false,
                off: false,
            })))
        }

        /// The same pool, eager ([`Pool::eager`]): for work whose input its workers fetch
        /// themselves.
        pub fn eager(self) -> Workers {
            self.0.borrow_mut().pool.eager = true;
            self
        }

        /// How many workers this device runs ([`Bounds::size`]).
        pub fn bound(&self) -> usize {
            let mut inner = self.0.borrow_mut();
            let bounds = inner.bounds;
            *inner.bound.get_or_insert_with(|| {
                let navigator = web_sys::window().map(|w| w.navigator());
                let cores = navigator.as_ref().map_or(2.0, |n| n.hardware_concurrency());
                let memory = navigator
                    .and_then(|n| js_sys::Reflect::get(&n, &"deviceMemory".into()).ok())
                    .and_then(|v| v.as_f64());
                bounds.size(cores, memory)
            })
        }

        /// How many jobs to have out at once: a couple per worker, so none waits for the page
        /// between jobs, and few enough that what is asked next still follows the camera.
        pub fn in_flight(&self) -> usize {
            2 * self.bound()
        }

        /// Whether workers cannot be had: callers do the work themselves.
        pub fn is_off(&self) -> bool {
            self.0.borrow().off
        }

        /// Ready workers with nothing to do ([`Pool::free`]).
        pub fn free(&self) -> usize {
            self.0.borrow().pool.free()
        }

        /// Keep `warm` workers however long they idle (started now if fewer run).
        pub fn keep_warm(&self, warm: usize) {
            self.0.borrow_mut().warm = warm;
            self.pump();
        }

        /// Keep the workers running however long they idle (`held`: more is likely to be asked any
        /// moment), without starting any; or let them go once idle again.
        pub fn hold(&self, held: bool) {
            self.0.borrow_mut().held = held;
        }

        /// Have `message` done under `key` at `priority`, building on `affinity`, `then` told
        /// what became of it. A key waiting or running is not asked twice (`then` is dropped).
        /// With workers off, `then` hears `Lost` at once.
        pub fn ask(
            &self,
            key: &str,
            priority: f64,
            affinity: Option<Affinity>,
            message: Message,
            then: impl FnOnce(Outcome) + 'static,
        ) {
            if self.is_off() {
                then(Outcome::Lost);
                return;
            }
            let job = Job { message, then: Box::new(then) };
            self.0.borrow_mut().pool.ask(key, job, priority, affinity);
            self.pump();
        }

        /// Move `key`, if it waits, to `priority`.
        pub fn prioritise(&self, key: &str, priority: f64) {
            self.0.borrow_mut().pool.prioritise(key, priority);
        }

        /// Cancel `key` (see [`Pool::cancel`]): its continuation is dropped unheard.
        pub fn cancel(&self, key: &str) {
            let gone = self.0.borrow_mut().pool.cancel(key);
            drop(gone);
        }

        /// Start workers for what waits, hand out what may start, let go the idle: after any
        /// change, and every frame.
        pub fn pump(&self) {
            let bound = self.bound();
            let mut failed = None;
            {
                let mut inner = self.0.borrow_mut();
                if inner.off {
                    return;
                }
                let (idle_ms, warm) = (inner.idle_ms, inner.warm);
                let kept = if inner.held { usize::MAX } else { warm };
                drop(inner.pool.idle(now(), idle_ms, kept));
                for _ in 0..inner.pool.to_start(bound, warm) {
                    let weak = Rc::downgrade(&self.0);
                    if let Err(why) = inner.pool.hire(|id| start(weak, id)) {
                        failed = Some(why);
                        break;
                    }
                }
                if failed.is_none() {
                    for assigned in inner.pool.assign(usize::MAX) {
                        if let Err(why) = post(assigned.worker, assigned.task, assigned.fresh) {
                            failed = Some(why);
                            break;
                        }
                    }
                }
            }
            if let Some(why) = failed {
                self.give_up(&why);
            }
        }

        /// No worker can be had (`why`): said once; every job left is `Lost`.
        fn give_up(&self, why: &str) {
            let tasks = {
                let mut inner = self.0.borrow_mut();
                if inner.off {
                    return;
                }
                inner.off = true;
                crate::platform::warn(&format!("integra: no {} workers, the page does their work ({why})", inner.name));
                let (workers, tasks) = inner.pool.disband();
                drop(workers);
                tasks
            };
            for task in tasks {
                (task.job.then)(Outcome::Lost);
            }
        }
    }

    /// Post `task` to `hand`, with what it starts from if it is `fresh`.
    fn post(hand: &Hand, task: &Task<Job>, fresh: bool) -> Result<(), String> {
        let message = js_sys::Object::new();
        let set = |name: &str, value: &wasm_bindgen::JsValue| {
            let _ = js_sys::Reflect::set(&message, &name.into(), value);
        };
        let transfer = js_sys::Array::new();
        set("kind", &task.job.message.kind.into());
        match &task.job.message.input {
            Input::Bytes(bytes) => {
                let buffer = js_sys::Uint8Array::from(bytes.as_slice()).buffer();
                set("input", &buffer);
                transfer.push(&buffer);
            }
            Input::Fetch(url) => set("url", &url.as_str().into()),
        }
        if fresh && let Some(extra) = &task.job.message.extra {
            let buffer = js_sys::Uint8Array::from(extra.as_slice()).buffer();
            set("extra", &buffer);
            transfer.push(&buffer);
        }
        hand.worker.post_message_with_transfer(&message, &transfer).map_err(|e| format!("{e:?}"))
    }

    /// Start a worker on the pool's script, handing it the client the page runs and its data.
    fn start(pool: Weak<RefCell<Inner>>, id: u32) -> Result<Hand, String> {
        let document = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
        let html = document.document_element().ok_or("no document element")?;
        let client = html.get_attribute("data-client-js").ok_or("the page names no client JS")?;
        let options = web_sys::WorkerOptions::new();
        options.set_type(web_sys::WorkerType::Module);
        let worker = web_sys::Worker::new_with_options(&script()?, &options).map_err(|e| format!("{e:?}"))?;
        let heard = pool.clone();
        let on_message = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
            if let Some(inner) = heard.upgrade() {
                answered(&Workers(inner), id, event.data());
            }
        });
        let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
            event.prevent_default();
            let why = event.dyn_ref::<web_sys::ErrorEvent>().map_or_else(|| "it failed".to_owned(), |e| e.message());
            if let Some(inner) = pool.upgrade() {
                crashed(&Workers(inner), id, &why);
            }
        });
        worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        let hello = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&hello, &"client".into(), &absolute(&client).into());
        let parts = html.get_attribute("data-data-parts").unwrap_or_default();
        let urls: js_sys::Array = parts.split_whitespace().map(|u| wasm_bindgen::JsValue::from_str(&absolute(u))).collect();
        let _ = js_sys::Reflect::set(&hello, &"data".into(), &urls.into());
        let _ = js_sys::Reflect::set(&hello, &"module".into(), &wasm_bindgen::module());
        let message = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&message, &"hello".into(), &hello);
        worker.post_message(&message).map_err(|e| format!("{e:?}"))?;
        Ok(Hand { worker, _on_message: on_message, _on_error: on_error })
    }

    /// Worker `id` said something: it is ready (or cannot be), or what became of its job.
    fn answered(workers: &Workers, id: u32, data: wasm_bindgen::JsValue) {
        let field = |name: &str| js_sys::Reflect::get(&data, &name.into()).unwrap_or(wasm_bindgen::JsValue::UNDEFINED);
        let error = field("error").as_string();
        if let Some(ready) = field("ready").as_bool() {
            if ready {
                workers.0.borrow_mut().pool.ready(id, now());
            } else {
                crashed(workers, id, error.as_deref().unwrap_or("it did not start"));
                return;
            }
        } else if field("crashed").as_bool() == Some(true) {
            // A trap in the module: its instance is not to be trusted again. The job is not
            // tried again (it trapped once), but the worker is started anew.
            let task = workers.0.borrow_mut().pool.finished(id, now());
            crashed(workers, id, error.as_deref().unwrap_or("it trapped"));
            if let Some(task) = task.filter(|t| !t.cancelled()) {
                (task.job.then)(Outcome::Failed(error.unwrap_or_default()));
            }
            return;
        } else {
            let task = workers.0.borrow_mut().pool.finished(id, now());
            if let Some(task) = task.filter(|t| !t.cancelled()) {
                let outcome = if field("fetched").as_bool() == Some(false) {
                    Outcome::Unfetched { why: error.unwrap_or_default(), answered: field("answered").as_bool() == Some(true) }
                } else {
                    match (error, field("parts").dyn_into::<js_sys::Array>()) {
                        (None, Ok(parts)) => Outcome::Done { parts, ms: field("ms").as_f64().unwrap_or(0.0) },
                        (error, _) => Outcome::Failed(error.unwrap_or_else(|| "the worker answered nothing".into())),
                    }
                };
                (task.job.then)(outcome);
            }
        }
        workers.pump();
    }

    /// Worker `id` died (`why`): started again, its job tried again once; too many in a row and
    /// the pool gives up.
    fn crashed(workers: &Workers, id: u32, why: &str) {
        let (worker, crash) = workers.0.borrow_mut().pool.crashed(id);
        if worker.is_none() {
            return;
        }
        drop(worker);
        let name = workers.0.borrow().name;
        crate::platform::warn(&format!("integra: a {name} worker stopped ({why}): starting another"));
        if let Some(task) = crash.failed.filter(|t| !t.cancelled()) {
            (task.job.then)(Outcome::Failed(format!("its worker stopped ({why})")));
        }
        if crash.off {
            workers.give_up(why);
        } else {
            workers.pump();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(keys: &[&str]) -> Pool<u32, ()> {
        let mut pool = Pool::default();
        for key in keys {
            pool.ask(key, (), 1.0, None);
        }
        pool
    }

    fn hire(pool: &mut Pool<u32, ()>, count: usize) {
        for _ in 0..count {
            let id = pool.hire(Ok::<_, ()>).unwrap();
            pool.ready(id, 0.0);
        }
    }

    fn handed(pool: &mut Pool<u32, ()>) -> Vec<(u32, String)> {
        pool.assign(usize::MAX).into_iter().map(|a| (*a.worker, a.task.key.clone())).collect()
    }

    #[test]
    fn one_bounds_function_by_cores_and_memory() {
        let bounds = Bounds { most: 3, gb_each: 2.0 };
        assert_eq!(bounds.size(16.0, Some(8.0)), 3);
        assert_eq!(bounds.size(4.0, Some(8.0)), 2);
        assert_eq!(bounds.size(1.0, Some(8.0)), 1);
        assert_eq!(bounds.size(16.0, Some(1.0)), 1);
        assert_eq!(bounds.size(16.0, Some(0.0)), bounds.size(16.0, None), "a device saying nothing");
        assert!(bounds.size(16.0, None) < 3, "a browser that does not say is taken to have little");
        assert_eq!(bounds.size(0.0, None), 1);
    }

    #[test]
    fn workers_start_for_the_work_waiting_up_to_the_bound_and_the_warm_ones() {
        let mut few: Pool<u32, ()> = pool(&["a"]);
        assert_eq!(few.to_start(3, 0), 1);
        let mut many = pool(&["a", "b", "c", "d", "e"]);
        assert_eq!(many.to_start(3, 0), 3);
        many.hire(Ok::<_, ()>).unwrap();
        many.hire(Ok::<_, ()>).unwrap();
        assert_eq!(many.to_start(3, 0), 1, "the two starting take two of the five");
        few.hire(Ok::<_, ()>).unwrap();
        assert_eq!(few.to_start(3, 0), 0, "the one starting will take it");
        let idle: Pool<u32, ()> = Pool::default();
        assert_eq!(idle.to_start(3, 1), 1, "one kept warm with nothing to do");
        assert_eq!(idle.to_start(3, 5), 3, "never past the bound");
    }

    #[test]
    fn the_least_priority_goes_first_then_the_first_asked() {
        let mut pool = pool(&[]);
        pool.ask("far", (), 30.0, None);
        pool.ask("near", (), 5.0, None);
        pool.ask("near too", (), 5.0, None);
        pool.ask("mid", (), 10.0, None);
        assert!(!pool.ask("mid", (), 0.0, None), "asked once");
        hire(&mut pool, 1);
        let mut order = Vec::new();
        for t in 0..4 {
            order.extend(handed(&mut pool).into_iter().map(|(_, k)| k));
            pool.finished(1, t as f64);
        }
        assert_eq!(order, ["near", "near too", "mid", "far"]);
    }

    /// As the camera moves, what waits is moved: moved, a job goes behind those of its new
    /// priority already waiting.
    #[test]
    fn a_waiting_job_is_moved_as_its_priority_changes() {
        let mut pool = pool(&[]);
        pool.ask("a", (), 1.0, None);
        pool.ask("b", (), 1.0, None);
        pool.ask("c", (), 0.0, None);
        pool.ask("d", (), 0.0, None);
        assert!(pool.prioritise("b", 0.0));
        assert!(pool.prioritise("c", 0.0), "unchanged: it keeps its place");
        assert!(!pool.prioritise("nothing", 0.0));
        hire(&mut pool, 1);
        let mut order = Vec::new();
        for t in 0..4 {
            order.extend(handed(&mut pool).into_iter().map(|(_, k)| k));
            pool.finished(1, t as f64);
        }
        assert_eq!(order, ["c", "d", "b", "a"]);
    }

    #[test]
    fn a_cancelled_job_waiting_never_runs_and_one_running_is_dropped() {
        let mut pool = pool(&["s:a", "s:b", "t:c"]);
        hire(&mut pool, 1);
        assert_eq!(handed(&mut pool), [(1, "s:a".to_owned())]);
        let gone = pool.cancel_where(|k| k.starts_with("s:"));
        assert_eq!(gone.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["s:b"]);
        assert!(!pool.has("s:a"), "running, but cancelled");
        assert!(pool.ask("s:a", (), 1.0, None), "asked anew beside the cancelled one");
        let done = pool.finished(1, 1.0).unwrap();
        assert!(done.cancelled(), "its answer is dropped");
        assert_eq!(handed(&mut pool), [(1, "t:c".to_owned())], "t:c asked before the new s:a");
    }

    #[test]
    fn what_may_start_is_bounded_by_the_room_given() {
        let mut pool = pool(&["a", "b", "c"]);
        hire(&mut pool, 3);
        assert_eq!(pool.assign(1).len(), 1, "one slot of room");
        assert_eq!(pool.assign(0).len(), 0);
        assert_eq!(pool.busy(), 1);
        assert_eq!(pool.free(), 0, "two idle, two waiting");
        assert_eq!(pool.assign(usize::MAX).len(), 2);
    }

    /// A job building on a map goes to the worker holding it, if free; another worker is fresh to
    /// it, and is handed what it starts from.
    #[test]
    fn a_job_goes_to_a_worker_holding_what_it_builds_on() {
        let mut pool: Pool<u32, ()> = Pool::default();
        hire(&mut pool, 2);
        pool.ask("m1", (), 0.0, Some(7));
        let first: Vec<(u32, bool)> = pool.assign(usize::MAX).into_iter().map(|a| (*a.worker, a.fresh)).collect();
        assert_eq!(first, [(1, true)], "fresh to map 7");
        pool.finished(1, 1.0);
        pool.ask("other", (), 0.0, None);
        pool.ask("m2", (), 1.0, Some(7));
        let next: Vec<(u32, String, bool)> =
            pool.assign(usize::MAX).into_iter().map(|a| (*a.worker, a.task.key.clone(), a.fresh)).collect();
        assert_eq!(next, [(1, "other".to_owned(), false), (2, "m2".to_owned(), true)]);
        pool.finished(1, 2.0);
        pool.finished(2, 2.0);
        pool.ask("m3", (), 0.0, Some(7));
        let last: Vec<(u32, bool)> = pool.assign(usize::MAX).into_iter().map(|a| (*a.worker, a.fresh)).collect();
        assert_eq!(last, [(1, false)], "worker 1 still holds map 7 ('other' built on nothing)");
    }

    /// In an eager pool, with no worker idle, a job goes to one still starting (its input fetched
    /// while it loads); an idle one is preferred. In any other it waits for one ready.
    #[test]
    fn a_starting_worker_takes_a_job_when_none_is_idle() {
        let mut patient = pool(&["a"]);
        patient.hire(Ok::<_, ()>).unwrap();
        assert!(handed(&mut patient).is_empty(), "not eager: it waits for the worker to be ready");
        let mut pool: Pool<u32, ()> = Pool::eager();
        pool.ask("a", (), 1.0, None);
        pool.ask("b", (), 1.0, None);
        let first = pool.hire(Ok::<_, ()>).unwrap();
        assert_eq!(handed(&mut pool), [(1, "a".to_owned())], "taken on while starting");
        pool.ready(first, 0.0);
        assert_eq!(pool.busy(), 1, "a late ready leaves it working");
        hire(&mut pool, 1);
        pool.hire(Ok::<_, ()>).unwrap();
        assert_eq!(handed(&mut pool), [(2, "b".to_owned())], "the idle one rather than the starting one");
    }
    #[test]
    fn idle_workers_go_but_the_warm_ones() {
        let mut pool = pool(&["a"]);
        hire(&mut pool, 3);
        handed(&mut pool);
        assert!(pool.idle(5.0, 10.0, 0).is_empty());
        let gone = pool.idle(11.0, 10.0, 2);
        assert_eq!(gone.len(), 1, "two kept warm: the busy one and one of the two idle");
        assert_eq!(pool.workers(), 2);
        pool.ask("b", (), 1.0, None);
        assert!(pool.idle(100.0, 10.0, 0).is_empty(), "nothing goes while work waits");
    }

    #[test]
    fn a_crashed_workers_job_is_tried_once_more_then_failed_and_crashes_in_a_row_give_up() {
        let mut pool = pool(&["a"]);
        hire(&mut pool, 1);
        handed(&mut pool);
        let (worker, crash) = pool.crashed(1);
        assert_eq!(worker, Some(1));
        assert!(crash.failed.is_none() && !crash.off, "tried again");
        assert_eq!(pool.waiting(), 1);
        hire(&mut pool, 1);
        assert_eq!(handed(&mut pool), [(2, "a".to_owned())]);
        let (_, crash) = pool.crashed(2);
        assert_eq!(crash.failed.map(|t| t.key), Some("a".to_owned()), "its second try: failed");
        assert!(!crash.off);
        pool.ask("b", (), 1.0, None);
        hire(&mut pool, 1);
        let (_, crash) = pool.crashed(3);
        assert!(crash.off, "three in a row");
        let (workers, tasks) = pool.disband();
        assert!(workers.is_empty());
        assert_eq!(tasks.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["b"], "handed back for the page");
    }

    #[test]
    fn a_job_done_ends_a_run_of_crashes() {
        let mut pool = pool(&["a", "b"]);
        hire(&mut pool, 1);
        pool.crashed(1);
        hire(&mut pool, 1);
        pool.crashed(2);
        hire(&mut pool, 1);
        handed(&mut pool);
        pool.finished(3, 1.0);
        hire(&mut pool, 1);
        assert!(!pool.crashed(4).1.off);
    }

    #[test]
    fn late_messages_keep_work_and_idle_deadlines() {
        let mut pool = pool(&["a"]);
        let id = pool.hire(Ok::<_, ()>).unwrap();
        assert!(pool.finished(id, 0.0).is_none(), "starting is no job done");
        assert!(pool.idle(100.0, 10.0, 0).is_empty(), "starting is not idle");
        pool.ready(id, 100.0);
        assert_eq!(handed(&mut pool), [(1, "a".to_owned())]);
        pool.ready(id, 101.0);
        assert!(pool.idle(200.0, 10.0, 0).is_empty(), "a late ready cannot retire a busy worker");
        assert_eq!(pool.finished(id, 200.0).map(|t| t.key), Some("a".to_owned()));
        pool.ready(id, 205.0);
        assert_eq!(pool.idle(211.0, 10.0, 0), [1], "a late ready cannot extend the idle deadline");
    }

    #[test]
    fn disbanding_hands_back_every_job_in_its_turn() {
        let mut pool = pool(&[]);
        pool.ask("a", (), 2.0, None);
        pool.ask("b", (), 1.0, None);
        pool.ask("c", (), 3.0, None);
        hire(&mut pool, 1);
        assert_eq!(handed(&mut pool), [(1, "b".to_owned())]);
        let (workers, tasks) = pool.disband();
        assert_eq!(workers, [1]);
        assert_eq!(tasks.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["b", "a", "c"]);
    }

    #[test]
    fn work_is_done_by_its_registered_kind() {
        register("twice", |input, extra| {
            let mut out = input.repeat(2);
            out.extend(extra.unwrap_or_default());
            Ok(Answer::Bytes(out))
        });
        let Ok(Answer::Bytes(out)) = work("twice", &[1, 2], Some(&[9])) else { panic!("registered") };
        assert_eq!(out, [1, 2, 1, 2, 9]);
        assert!(work("nothing", &[], None).is_err());
    }
}
