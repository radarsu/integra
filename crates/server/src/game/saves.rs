//! Saves and the journal: taken on the simulation thread, written on a thread of their own.
//!
//! Every durable partition hosted here (the game's own, a place founded, an instance the game
//! keeps) is stored under its lease's epoch ([`integra_host::Store`]). Once it is hosted, its
//! first save under that epoch ([`Save::Begin`]: `Store::begin`, the snapshot its journal starts
//! from) goes to the writer before anything else of that epoch, then every tick it steps goes to
//! its journal ([`Save::Ticks`], `integra_host::Journal`, which puts what it holds as a segment
//! every `JOURNAL_FLUSH`), and every `--save-every-secs` a snapshot ([`Save::Snapshot`]). A
//! partition that stops stepping (nobody in it) has its journal flushed ([`Save::Flush`]); one let
//! go is flushed and saved a last time ([`Save::Close`]); at shutdown every one is saved, and every
//! journal flushed as the writer ends. A crash loses the ticks its journals held and had not put
//! yet, and those on their way to the writer: about `JOURNAL_FLUSH` of play.
//!
//! **Nothing journaled is dropped, and the simulation never waits for the disk.** The queue into
//! the writer is unbounded; what it holds is counted ([`Writes`]). A periodic save, a let-go
//! save and a line of telemetry are *offered*: put off (to the next save, the next check, never)
//! while [`SAVE_QUEUE`] of them wait already. A tick's journal is always queued (one batch per
//! server tick, every partition that stepped in it): held back on this side it would have to be
//! held in order with everything after it, which is what the queue is. If the oldest batch the
//! writer has not taken was queued [`JOURNAL_BACKLOG`] ago, the server stops with an error, as it
//! does when the writer fails: past that, a crash would lose more than a journal is for, and
//! memory would grow without bound.
//!
//! What waits for a save to be written (hosting a partition again loads it only once its last
//! save is written; hosting anything after the game started over waits for the erasing) waits on
//! a [`Done`], off the simulation thread.

use super::*;

use std::collections::HashMap as JournalMap;
use std::io::Write as _;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::AtomicU64 as Taken;

use integra_host::{Backend, Journal, JournalTick};

/// How many offered writes (saves, telemetry) may wait for the writer before more are put off.
pub(crate) const SAVE_QUEUE: usize = 64;
/// How far behind the simulation (in play) the journal's writes may fall before the server stops.
pub(crate) const JOURNAL_BACKLOG: Duration = Duration::from_secs(30);

/// Something on its way to the writer.
pub(crate) enum Save {
    /// Partition `name` is hosted under `Store`'s epoch from now on: its first save under it
    /// (`Store::begin`), and its journal from that snapshot. A journal it had under an older
    /// epoch is dropped unflushed: the snapshot covers it.
    Begin(String, Store, Stored),
    /// One server tick's journal: each durable partition that stepped, and its tick.
    Ticks(Vec<(String, JournalTick)>),
    /// A periodic save of partition `name`, through its journal (`Journal::save`).
    Snapshot(String, Stored),
    /// Partition `name` stopped stepping: its journal is flushed.
    Flush(String),
    /// Partition `name` is let go: its journal flushed, then saved a last time and closed; the
    /// [`Done`] is set once that is written (or could not be).
    Close(String, Stored, Arc<Done>),
    /// Erase every partition the worlds keep, every journal dropped (the game starts over), then
    /// set the [`Done`].
    Erase(Arc<dyn Backend>, Arc<Done>),
    /// A line to append to a file (`TELEMETRY_FILE`, `RULES_FILE`).
    Telemetry(PathBuf, String),
    /// Tests: stop where it is, as a crash would, flushing nothing more.
    #[cfg(test)]
    Crash,
}

/// Something one thread does that others may wait for: set once, waited on by anyone.
#[derive(Default)]
pub(crate) struct Done {
    done: Mutex<bool>,
    set: std::sync::Condvar,
}

impl Done {
    pub(crate) fn new() -> Arc<Done> {
        Arc::new(Done::default())
    }

    /// It is done: everyone waiting goes on.
    pub(crate) fn set(&self) {
        *self.done.lock().unwrap() = true;
        self.set.notify_all();
    }

    /// Whether it is done already.
    pub(crate) fn is_set(&self) -> bool {
        *self.done.lock().unwrap()
    }

    /// Wait until it is done.
    pub(crate) fn wait(&self) {
        let mut done = self.done.lock().unwrap();
        while !*done {
            done = self.set.wait(done).unwrap();
        }
    }
}

/// The simulation's way into the writer (see the module docs).
pub(crate) struct Writes {
    tx: std::sync::mpsc::Sender<Save>,
    /// Writes queued and not taken yet, other than journal batches.
    queued: Arc<AtomicUsize>,
    /// How many journal batches the writer has taken so far.
    taken: Arc<Taken>,
    /// When each journal batch it has not taken yet was queued, by number, oldest first.
    waiting: Mutex<VecDeque<(u64, Instant)>>,
    /// Journal batches queued so far: the number of the next.
    sent: AtomicU64,
}

/// The writer stopped, or fell too far behind: why, when it does not say so itself.
#[derive(Debug)]
pub(crate) struct SaveError(pub(crate) Option<String>);

impl Writes {
    /// Queue `save`, however many wait: what must reach the disk (a first save, a last save of a
    /// partition the control plane moved, erasing, a save at shutdown).
    pub(crate) fn send(&self, save: Save) -> Result<(), SaveError> {
        self.queued.fetch_add(1, Ordering::Relaxed);
        self.tx.send(save).map_err(|_| SaveError(None))
    }

    /// Queue `save` unless [`SAVE_QUEUE`] writes wait already: false then, and it is put off.
    pub(crate) fn offer(&self, save: Save) -> Result<bool, SaveError> {
        if self.queued.load(Ordering::Relaxed) >= SAVE_QUEUE {
            return Ok(false);
        }
        self.send(save).map(|()| true)
    }

    /// Queue one tick's journal (nothing if it is empty). An error once the oldest batch the
    /// writer has not taken was queued [`JOURNAL_BACKLOG`] ago.
    pub(crate) fn journal(&self, ticks: Vec<(String, JournalTick)>) -> Result<(), SaveError> {
        if ticks.is_empty() {
            return Ok(());
        }
        let mut waiting = self.waiting.lock().unwrap();
        let taken = self.taken.load(Ordering::Relaxed);
        while waiting.front().is_some_and(|&(n, _)| n < taken) {
            waiting.pop_front();
        }
        if let Some((_, since)) = waiting.front()
            && since.elapsed() >= JOURNAL_BACKLOG
        {
            return Err(SaveError(Some(format!(
                "the stored worlds' writer fell {} s behind the journal: the disk (or object store) cannot keep up",
                JOURNAL_BACKLOG.as_secs()
            ))));
        }
        waiting.push_back((self.sent.fetch_add(1, Ordering::Relaxed), Instant::now()));
        self.tx.send(Save::Ticks(ticks)).map_err(|_| SaveError(None))
    }
}

/// Start the thread that writes saves and journals: it takes each in turn and never holds the
/// simulation up. Dropping the [`Writes`] ends it once
/// everything queued is written, every journal flushed. The first write that fails ends it with
/// that error, which the simulation thread hears ([`SaveError`]) and stops the server with:
/// nothing it is handed after would reach the disk either.
pub(crate) fn start_writer() -> (Writes, JoinHandle<Result<(), String>>) {
    let (tx, rx) = std::sync::mpsc::channel::<Save>();
    let queued = Arc::new(AtomicUsize::new(0));
    let taken = Arc::new(Taken::new(0));
    let writes = Writes {
        tx,
        queued: queued.clone(),
        taken: taken.clone(),
        waiting: Mutex::new(VecDeque::new()),
        sent: AtomicU64::new(0),
    };
    let thread = thread::Builder::new()
        .name("writer".into())
        .spawn(move || {
            let mut journals: JournalMap<String, Journal> = JournalMap::new();
            let journal = |journals: &mut JournalMap<String, Journal>, name: &str| {
                journals.remove(name).ok_or_else(|| format!("`{name}` has no journal here: it was never begun"))
            };
            for save in rx {
                if matches!(save, Save::Ticks(_)) {
                    taken.fetch_add(1, Ordering::Relaxed);
                } else {
                    queued.fetch_sub(1, Ordering::Relaxed);
                }
                match save {
                    Save::Begin(name, store, stored) => {
                        journals.remove(&name);
                        store.begin(&stored).map_err(|e| format!("could not begin {store}: {e}"))?;
                        journals.insert(name, Journal::new(store));
                    }
                    Save::Ticks(batch) => {
                        for (name, tick) in batch {
                            let entry = journals.get_mut(&name);
                            let journal = entry.ok_or_else(|| format!("a tick of `{name}`, which has no journal"))?;
                            journal.append(tick).map_err(|e| format!("could not journal {}: {e}", journal.store()))?;
                        }
                    }
                    Save::Snapshot(name, stored) => {
                        let mut kept = journal(&mut journals, &name)?;
                        kept.save(&stored).map_err(|e| format!("could not save {}: {e}", kept.store()))?;
                        journals.insert(name, kept);
                    }
                    Save::Flush(name) => {
                        if let Some(kept) = journals.get_mut(&name) {
                            kept.flush().map_err(|e| format!("could not journal {}: {e}", kept.store()))?;
                        }
                    }
                    Save::Close(name, stored, written) => {
                        let result = journal(&mut journals, &name).and_then(|mut kept| {
                            kept.flush()
                                .and_then(|()| kept.save(&stored))
                                .map_err(|e| format!("could not save {}: {e}", kept.store()))
                        });
                        written.set();
                        result?
                    }
                    Save::Erase(backend, erased) => {
                        journals.clear();
                        let result = crate::reset::erase(&backend);
                        erased.set();
                        result.map_err(|e| format!("could not erase the worlds in {}: {e}", backend.location()))?
                    }
                    // Telemetry is no save: a line that cannot be written is lost, and said so.
                    Save::Telemetry(path, line) => {
                        if let Err(e) = append(&path, &line) {
                            eprintln!("integra-server: could not write {}: {e}", path.display());
                        }
                    }
                    #[cfg(test)]
                    Save::Crash => return Ok(()),
                }
            }
            // The simulation is done: what every journal holds goes out.
            for kept in journals.values_mut() {
                kept.flush().map_err(|e| format!("could not journal {}: {e}", kept.store()))?;
            }
            Ok(())
        })
        .expect("a thread can be spawned");
    (writes, thread)
}

/// Append `line` to the file at `path`, in a folder made if it is not there: a node that hosts nothing yet has not
/// begun its recording.
pub(super) fn append(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "{line}")
}

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// Hand every durable partition's state that changed since it was last handed over to the
    /// writer: queued whatever waits if `blocking` (at shutdown), else offered, and what is put
    /// off goes with the next save.
    pub(crate) fn save_all(&mut self, writes: &Writes, blocking: bool) -> Result<(), SaveError> {
        for hosted in &mut self.hosted {
            let Some(store) = &hosted.store else { continue };
            // A partition nobody was in since did not step: what is stored is what it holds.
            if hosted.last_saved == Some(hosted.authority.partition().tick()) {
                continue;
            }
            let stored = Stored::of(hosted.authority.partition(), hosted.level.as_deref(), store.epoch());
            let tick = stored.tick();
            let save = Save::Snapshot(hosted.name.clone(), stored);
            if blocking {
                writes.send(save)?;
            } else if !writes.offer(save)? {
                eprintln!("integra-server: save of `{}` put off: the disk is behind", hosted.name);
                continue;
            }
            hosted.last_saved = Some(tick);
        }
        Ok(())
    }

    /// Hand the writer the tick every durable partition just stepped (taken where it stepped,
    /// `Hosted::tick`), as one batch, and have the journal of each one that did not step flushed
    /// if it stepped since its last flush (see the module docs).
    pub(crate) fn journal(&mut self, writes: &Writes) -> Result<(), SaveError> {
        let mut batch = Vec::new();
        for hosted in &mut self.hosted {
            if let Some(why) = hosted.journal_error.take() {
                return Err(SaveError(Some(format!("cannot journal `{}`: {why}", hosted.name))));
            }
            if hosted.store.is_none() {
                continue;
            }
            if hosted.stepped {
                batch.extend(hosted.journal.drain(..).map(|tick| (hosted.name.clone(), tick)));
                hosted.unflushed = true;
            } else if hosted.unflushed {
                hosted.unflushed = false;
                writes.send(Save::Flush(hosted.name.clone()))?;
            }
        }
        writes.journal(batch)
    }

    /// Partition `key` is hosted under its store's epoch from now: its first save under it, the
    /// start of its journal (see the module docs).
    pub(crate) fn begin_store(&mut self, key: Key, writes: &Writes) -> Result<(), SaveError> {
        let hosted = &mut self.hosted[key];
        let Some(store) = &hosted.store else { return Ok(()) };
        hosted.journal.clear();
        let stored = Stored::of(hosted.authority.partition(), hosted.level.as_deref(), store.epoch());
        hosted.last_saved = Some(stored.tick());
        writes.send(Save::Begin(hosted.name.clone(), store.clone(), stored))
    }
}
