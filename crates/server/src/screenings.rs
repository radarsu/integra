//! Screenings: episodes (`Observed::episodes`: a fight, a match) watched by clients whose actors
//! stay where they are, live or replayed.
//!
//! A screening is a copy of a partition, stepped by the same inputs on a thread of its own, and
//! sent to its watchers as views ([`Game::replication`], [`Observed::overview`]). The simulation
//! thread only hands it inputs, so watching costs a tick almost nothing.
//!
//! - **Live**, one per watched partition: it starts from the newest state the partition's
//!   [`History`] kept from at least `Watching::delay` ago, catches up on the inputs since, and
//!   then steps each tick's input once it is that far behind the live one. Each watcher sees it
//!   through a participant's eyes (`Game::replication` of that actor): one of the watcher's side
//!   when any takes part, else anyone in it. Its watchers' episode over (and the tail shown), each
//!   is told it is.
//! - **Replay**, one per watcher: a [`Tape`] of the partition's recording, from `Watching::lead`
//!   before the episode began to `Watching::tail` after it ended, read as the disk has it,
//!   played at the speed the watcher asks, held still, gone back to. Seen whole
//!   (`Observed::overview`).
//!
//! A watcher's states go into its session's own state slot, which the simulation thread stops
//! filling while it watches; its *gate* is closed by the simulation thread before it fills it
//! again, so no screening state can follow the message that ends the screening. A watcher on
//! another node is one more [`Watcher`], whose slot and queues the fleet's relay drains and sends
//! to that node (`fleet::relay`); the screening tells them apart by nothing. Content its
//! states name goes first, as the simulation thread's does; a screening keeps what its world
//! names in the store (`content::touch`) as long as it runs.
//! Watchers forget content unnamed for a while (`game::Known`), before clients may collect it,
//! aged by maintenance cycles that run about once a real second, even while a replay is paused;
//! seeking and playback speed do not change the lifetime of this knowledge.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use integra_host::Tape;
use integra_kernel::content::{self, ContentHash};
use integra_kernel::{ActorId, Game, Observed, Partition, Signals, Snapshot, TickInput, ViewCache, World};
use integra_protocol::{Cut, Head, MAX_SNAPSHOT_BYTES, Screening, ServerMsg};

use crate::game::{ContentOut, Known, States};
use crate::net::Control;

#[cfg(test)]
mod tests;

/// How many ticks of input a live screening may fall behind by before it is given up.
const INBOX: usize = 1200;
/// The most ticks a replay steps between two looks at its inbox.
const MAX_STEPS: usize = 120;
/// How long a replay waits for the disk to hold the inputs it needs before giving up.
const DISK_PATIENCE: Duration = Duration::from_secs(20);
/// The actor a view is of when there is nobody to see through: it sees what nobody sees.
const NOBODY: ActorId = ActorId(u32::MAX);
/// Real time, in a replay's speed (quarters of it).
pub(crate) const REAL_TIME: u8 = 4;
/// The fastest a replay plays.
pub(crate) const MAX_SPEED: u8 = 32;

/// The states a partition went through lately, kept while someone could want to watch it live:
/// snapshots every `delay` ticks (always one from at least `delay` ago, once there has been
/// time), and every input since the oldest.
pub(crate) struct History<C> {
    snapshots: VecDeque<(u64, Snapshot)>,
    inputs: VecDeque<TickInput<C>>,
}

impl<C: Clone> History<C> {
    pub fn new() -> Self {
        History { snapshots: VecDeque::new(), inputs: VecDeque::new() }
    }

    /// After a tick: `input` made `after`. Kept while `active` (an episode is going on, or the
    /// partition is screened), forgotten once not.
    pub fn record<G: Game<Command = C>>(
        &mut self,
        input: &TickInput<C>,
        after: &Partition<G>,
        active: bool,
        delay: u64,
    ) {
        if !active {
            self.snapshots.clear();
            self.inputs.clear();
            return;
        }
        let tick = after.tick();
        // Every input since the first snapshot is kept, those of ticks snapshotted too: a
        // screening starts from the oldest snapshot and steps through every later one.
        let first = self.snapshots.is_empty();
        if self.snapshots.back().is_none_or(|(at, _)| tick >= at + delay.max(1)) {
            self.snapshots.push_back((tick, after.snapshot()));
        }
        if !first {
            self.inputs.push_back(input.clone());
        }
        // The oldest is needed only while the next is not old enough yet.
        while self.snapshots.len() >= 2 && self.snapshots[1].0 + delay <= tick {
            self.snapshots.pop_front();
        }
        let from = self.snapshots.front().map_or(u64::MAX, |(at, _)| *at);
        while self.inputs.front().is_some_and(|i| i.tick < from) {
            self.inputs.pop_front();
        }
    }

    /// Where a live screening starts: the oldest snapshot kept, and every input since.
    pub fn start(&self) -> Option<(Snapshot, Vec<TickInput<C>>)> {
        let (_, snapshot) = self.snapshots.front()?;
        Some((snapshot.clone(), self.inputs.iter().cloned().collect()))
    }
}

/// Where one watcher's states go: what a screening holds of a session.
pub(crate) struct Watcher {
    pub session: u64,
    /// The episode it watches (its listing's key).
    pub key: u64,
    pub states: Arc<States>,
    pub content: ContentOut,
    pub controls: tokio::sync::mpsc::Sender<Control>,
    /// Open while the screening may fill `states`: closed (under its lock) by the simulation
    /// thread before it fills them again.
    pub gate: Arc<Mutex<bool>>,
    /// The content its connection holds (inherited from its session, so it keeps its age),
    /// aged by the screening's own collections.
    pub known: Known,
    /// Live: whose eyes it asked to see through, and who may be seen through.
    pub through: Option<ActorId>,
    pub followable: Vec<ActorId>,
    /// Live: the tick its episode ended at, once it has; shown on for the tail, then it is over.
    pub until: Option<u64>,
    /// Whom it was last told it sees through, or follows.
    pub following: Option<ActorId>,
    /// What its view kept of the columns it was last sent (`Game::replication`).
    pub view: ViewCache,
}

impl Watcher {
    /// One real-time maintenance cycle, independent of the screening's tick or playback speed.
    fn collect(&mut self, reachable: &HashSet<ContentHash>) {
        self.known.collect(|hash| reachable.contains(hash));
    }

    fn tell(&self, screening: Screening) {
        let _ = self.controls.try_send(Control::Message(ServerMsg::Screening(screening)));
    }
}

/// What the simulation thread tells a screening.
pub(crate) enum ToScreen<C> {
    /// Live: the input of the live partition's latest tick.
    Input(TickInput<C>),
    Watch(Box<Watcher>),
    Unwatch(u64),
    /// A session asks to see through, or follow, `actor`.
    Follow {
        session: u64,
        actor: ActorId,
    },
    /// Live: who may be seen through now, by the watchers of episode `key`.
    Followable {
        session: u64,
        actors: Vec<ActorId>,
    },
    /// Live: episode `key` ended at tick `at`.
    Ended {
        key: u64,
        at: u64,
    },
    /// A replay's speed, and where to go.
    Play(u8),
    Seek(u64),
}

/// What a screening tells the simulation thread.
pub(crate) enum Report {
    /// The screening of `key` is over for `session`, and why (for people).
    Over { session: u64, key: u64, why: String },
}

/// A screening running on its thread.
pub(crate) struct Screen<C> {
    pub tx: SyncSender<ToScreen<C>>,
    /// The sessions watching it.
    pub watchers: Vec<u64>,
}

/// Start a live screening of a partition from what its history kept: `delay` ticks behind it,
/// episodes shown on for `tail` ticks after they end, a state to its watchers at most every
/// `state_every` ticks (`Config::state_every`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn live<G: Observed>(
    name: &str,
    start: Snapshot,
    inputs: Vec<TickInput<G::Command>>,
    delay: u64,
    tail: u64,
    state_every: u64,
    report: std::sync::mpsc::Sender<Report>,
) -> std::io::Result<Screen<G::Command>> {
    let (tx, rx) = sync_channel(INBOX + inputs.len());
    for input in inputs {
        let _ = tx.try_send(ToScreen::Input(input));
    }
    thread::Builder::new().name(format!("screening {name}")).spawn(move || {
        let mut watchers = Vec::new();
        if let Err(why) = run_live::<G>(start, delay, tail, state_every, &rx, &report, &mut watchers) {
            eprintln!("integra-server: a live screening stopped: {why}");
            over(&report, &mut watchers, &rx, "The screening was lost");
        }
    })?;
    Ok(Screen { tx, watchers: Vec::new() })
}

/// Start replaying an episode for one watcher: ticks `from..=to` of the run in `dir`, a state
/// at most `every`.
pub(crate) fn replay<G: Observed>(
    dir: PathBuf,
    from: u64,
    to: u64,
    every: Duration,
    followable: Vec<ActorId>,
    watcher: Watcher,
    report: std::sync::mpsc::Sender<Report>,
) -> std::io::Result<Screen<G::Command>> {
    let (tx, rx) = sync_channel(64);
    let session = watcher.session;
    thread::Builder::new().name("replay".into()).spawn(move || {
        let mut watchers = vec![watcher];
        let result = run_replay::<G>(&dir, from, to, every, &followable, &rx, &mut watchers);
        if let Err(why) = result {
            eprintln!("integra-server: a replay of {} stopped: {why}", dir.display());
            over(&report, &mut watchers, &rx, "This replay cannot be shown");
        }
    })?;
    Ok(Screen { tx, watchers: vec![session] })
}

/// Tell the simulation thread every watcher (those it has and those on their way) is done.
fn over<C>(
    report: &std::sync::mpsc::Sender<Report>,
    watchers: &mut Vec<Watcher>,
    rx: &Receiver<ToScreen<C>>,
    why: &str,
) {
    while let Ok(message) = rx.try_recv() {
        if let ToScreen::Watch(w) = message {
            watchers.push(*w);
        }
    }
    for w in watchers.drain(..) {
        let _ = report.send(Report::Over { session: w.session, key: w.key, why: why.to_string() });
    }
}

fn run_live<G: Observed>(
    start: Snapshot,
    delay: u64,
    tail: u64,
    state_every: u64,
    rx: &Receiver<ToScreen<G::Command>>,
    report: &std::sync::mpsc::Sender<Report>,
    watchers: &mut Vec<Watcher>,
) -> Result<(), String> {
    let mut partition = Partition::<G>::from_snapshot(start.as_bytes()).map_err(|e| e.to_string())?;
    let mut queue: VecDeque<TickInput<G::Command>> = VecDeque::new();
    // The live partition's tick: one past the newest input.
    let mut newest = partition.tick();
    let mut touched = Instant::now();
    let mut fresh = false;
    // The tick last published: states are due by ticks, not by the clock, since an input comes a
    // tick after the last one give or take a little, and every one that came early would wait for
    // the next.
    let mut shown = partition.tick();
    // The signals of the ticks stepped since the last publish.
    let mut said: Vec<Signals> = Vec::new();
    loop {
        let mut message = match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(message) => Some(message),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        while let Some(m) = message {
            match m {
                ToScreen::Input(input) => {
                    newest = newest.max(input.tick + 1);
                    queue.push_back(input);
                }
                ToScreen::Watch(w) => {
                    watchers.push(*w);
                    fresh = true;
                }
                ToScreen::Unwatch(session) => watchers.retain(|w| w.session != session),
                ToScreen::Follow { session, actor } => {
                    if let Some(w) = watchers.iter_mut().find(|w| w.session == session) {
                        w.through = Some(actor);
                        fresh = true;
                    }
                }
                ToScreen::Followable { session, actors } => {
                    if let Some(w) = watchers.iter_mut().find(|w| w.session == session) {
                        w.followable = actors;
                    }
                }
                ToScreen::Ended { key, at } => {
                    for w in watchers.iter_mut().filter(|w| w.key == key) {
                        w.until = Some(at + tail);
                    }
                }
                ToScreen::Play(_) | ToScreen::Seek(_) => {}
            }
            message = match rx.try_recv() {
                Ok(m) => Some(m),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return Ok(()),
            };
        }
        let mut stepped = false;
        while queue.front().is_some_and(|i| i.tick + delay < newest) {
            let input = queue.pop_front().expect("looked at");
            if input.tick < partition.tick() {
                continue;
            }
            if input.tick > partition.tick() {
                return Err(format!("input of tick {} for a world at tick {}", input.tick, partition.tick()));
            }
            partition.step(&input);
            keep_signals(&mut said, partition.world());
            stepped = true;
        }
        // Never anything newer than `delay` behind: a new watcher of an episode younger than that
        // waits for it.
        let due = fresh || (stepped && partition.tick() >= shown + state_every);
        if due && partition.tick() + delay <= newest {
            fresh = false;
            shown = partition.tick();
            let failed = publish::<G>(partition.world(), &std::mem::take(&mut said), watchers, false);
            let tick = partition.tick();
            watchers.retain(|w| {
                let why = if failed.contains(&w.session) {
                    "Your connection could not keep up with the screening"
                } else if w.until.is_some_and(|until| tick >= until) {
                    "The battle is over"
                } else {
                    return true;
                };
                let _ = report.send(Report::Over { session: w.session, key: w.key, why: why.into() });
                false
            });
        }
        if touched.elapsed() >= Duration::from_secs(1) {
            touched = Instant::now();
            keep_content::<G>(partition.world(), watchers);
        }
    }
}

fn run_replay<G: Observed>(
    dir: &std::path::Path,
    from: u64,
    to: u64,
    every: Duration,
    followable: &[ActorId],
    rx: &Receiver<ToScreen<G::Command>>,
    watchers: &mut [Watcher],
) -> Result<(), String> {
    let mut tape = Tape::<G>::open(dir).map_err(|e| e.to_string())?;
    // An episode under way when the run began is shown from the run's start.
    let from = from.max(tape.manifest().start_tick);
    let mut partition = seek(&mut tape, from)?;
    let from = from.max(partition.tick());
    let to = to.max(from);
    let mut speed = REAL_TIME;
    let mut owed = 0.0f64;
    let mut last = Instant::now();
    let mut told = Instant::now();
    let mut touched = Instant::now();
    let mut fresh = true;
    // When the next state is due.
    let mut due = Instant::now();
    let mut said: Vec<Signals> = Vec::new();
    tell_playing(watchers, partition.tick(), speed);
    if let Some(&actor) = followable.first() {
        for w in watchers.iter_mut() {
            w.following = Some(actor);
            w.tell(Screening::Following { actor });
        }
    }
    loop {
        match rx.recv_timeout(Duration::from_millis(1000 / G::TICK_HZ.max(1) as u64)) {
            Ok(ToScreen::Play(s)) => {
                speed = s.min(MAX_SPEED);
                if partition.tick() >= to && speed > 0 {
                    partition = seek(&mut tape, from)?;
                    // The time that took is not the replay's to make up.
                    (owed, last) = (0.0, Instant::now());
                    fresh = true;
                }
                tell_playing(watchers, partition.tick(), speed);
            }
            Ok(ToScreen::Seek(tick)) => {
                partition = seek(&mut tape, tick.clamp(from, to))?;
                (owed, last) = (0.0, Instant::now());
                said.clear();
                fresh = true;
                tell_playing(watchers, partition.tick(), speed);
            }
            Ok(ToScreen::Follow { actor, .. }) => {
                if followable.contains(&actor) {
                    for w in watchers.iter_mut() {
                        w.following = Some(actor);
                        w.tell(Screening::Following { actor });
                    }
                }
            }
            Ok(ToScreen::Unwatch(_)) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        owed += now.duration_since(last).as_secs_f64() * G::TICK_HZ as f64 * speed as f64 / REAL_TIME as f64;
        last = now;
        let mut steps = 0;
        while owed >= 1.0 && partition.tick() < to && steps < MAX_STEPS {
            let Some(input) = tape.next_input().map_err(|e| e.to_string())? else { break };
            partition.step(&input);
            keep_signals(&mut said, partition.world());
            owed -= 1.0;
            steps += 1;
        }
        if partition.tick() >= to || speed == 0 {
            owed = 0.0;
        }
        if partition.tick() >= to && speed > 0 {
            speed = 0;
            tell_playing(watchers, partition.tick(), speed);
        }
        let ended = steps > 0 && partition.tick() >= to;
        if fresh || ended || (steps > 0 && now >= due) {
            fresh = false;
            due = next_due(due, now, every);
            if !publish::<G>(partition.world(), &std::mem::take(&mut said), watchers, true).is_empty() {
                return Err("the watcher's connection could not keep up".into());
            }
        }
        if speed > 0 && told.elapsed() >= Duration::from_secs(1) {
            told = Instant::now();
            tell_playing(watchers, partition.tick(), speed);
        }
        if touched.elapsed() >= Duration::from_secs(1) {
            touched = Instant::now();
            keep_content::<G>(partition.world(), watchers);
        }
    }
}

/// When a replay's next state is due, after one that was due at `due` and went at `now`: `every`
/// after that was due, so that one that went late (a replay looks up about once a tick) does not
/// put off all those after it.
fn next_due(due: Instant, now: Instant, every: Duration) -> Instant {
    (due + every).max(now)
}

/// The run's world at `tick`: from the snapshot before it, stepped on with the inputs between,
/// waiting for the disk to hold them if it does not yet.
fn seek<G: Game>(tape: &mut Tape<G>, tick: u64) -> Result<Partition<G>, String> {
    let mut partition = tape.seek(tick).map_err(|e| e.to_string())?;
    let mut waited = Instant::now();
    while partition.tick() < tick {
        match tape.next_input().map_err(|e| e.to_string())? {
            Some(input) => {
                partition.step(&input);
                waited = Instant::now();
            }
            None if waited.elapsed() < DISK_PATIENCE => thread::sleep(Duration::from_millis(100)),
            None => return Err(format!("the recording ends at tick {}", partition.tick())),
        }
    }
    Ok(partition)
}

fn tell_playing(watchers: &[Watcher], tick: u64, speed: u8) {
    for w in watchers {
        w.tell(Screening::Playing { tick, speed });
    }
}

/// Keep what `world` names in the store while it is screened.
fn keep_content<G: Game>(world: &World, watchers: &mut [Watcher]) {
    let roots = G::content(world);
    for &root in &roots {
        content::touch(root);
    }
    if watchers.iter().any(|w| !w.known.is_empty()) {
        let reachable = content::reachable(&roots).into_iter().map(|(h, _)| h).collect();
        for w in watchers {
            w.collect(&reachable);
        }
    }
}

/// Whether `actor` plays in `world`.
fn present<G: Game>(world: &World, actor: ActorId) -> bool {
    G::last_commands(world).iter().any(|c| c.actor == actor)
}

/// Keep what the tick `world` just stepped emitted, for the next publish: at most [`MAX_STEPS`]
/// ticks of it (a replay played fast shows what it can, not a flood).
fn keep_signals(said: &mut Vec<Signals>, world: &World) {
    if !world.signals().is_empty() {
        // Nor what one player's client alone is told: a watcher is none of theirs.
        said.push(world.signals().without_private(world.schema()).own_to(world.schema(), None));
    }
    if said.len() > MAX_STEPS {
        said.remove(0);
    }
}

/// The world as each watcher is to see it now: the content it names that the watcher lacks,
/// then the signals of the ticks since the last publish (`said`) and the state, unless its gate
/// is closed. Live, through the eyes of whom it asked to see
/// through if they are there, else of the first who may be seen through and is; a replay, whole
/// (`Observed::overview`). Returns the watchers whose connection could not take it (their content
/// queue is full, or the state too big): nothing more can be sent them that names content.
fn publish<G: Observed>(world: &World, said: &[Signals], watchers: &mut [Watcher], overview: bool) -> Vec<u64> {
    let started = Instant::now();
    let mut failed = Vec::new();
    let roots = G::content(world);
    let views = (!overview).then(|| G::replication(world));
    // The whole is one snapshot for every watcher: cut once, shared by their encoders.
    let whole = overview.then(|| Arc::new(Cut::new(G::overview(world).into_bytes())));
    for w in watchers.iter_mut() {
        let missing = w.known.missing(&roots);
        if !missing.is_empty() && w.content.send(missing).is_err() {
            failed.push(w.session);
            continue;
        }
        let mut signals = Vec::new();
        let cut = match (&views, &whole) {
            (_, Some(whole)) => {
                for batch in said {
                    batch.encode(&mut signals);
                }
                whole.clone()
            }
            (Some(views), None) => {
                let actor = w
                    .through
                    .filter(|a| present::<G>(world, *a))
                    .or_else(|| w.followable.iter().copied().find(|a| present::<G>(world, *a)));
                if let Some(a) = actor.filter(|a| Some(*a) != w.following) {
                    w.following = Some(a);
                    w.tell(Screening::Following { actor: a });
                }
                let snapshot = views.snapshot(actor.unwrap_or(NOBODY), &mut w.view).into_bytes();
                for batch in said {
                    let seen = views.signals(actor.unwrap_or(NOBODY), batch);
                    if !seen.is_empty() {
                        seen.encode(&mut signals);
                    }
                }
                let marks = w.view.take_marks(&snapshot).unwrap_or_default();
                Arc::new(Cut::marked(snapshot, marks))
            }
            (None, None) => unreachable!("a view or the whole"),
        };
        if cut.snapshot().len() > MAX_SNAPSHOT_BYTES {
            failed.push(w.session);
            continue;
        }
        let open = w.gate.lock().unwrap();
        if *open {
            if w.content.send_signals(signals).is_err() {
                failed.push(w.session);
                continue;
            }
            w.states.send(Head::default(), cut, started);
        }
    }
    failed
}
