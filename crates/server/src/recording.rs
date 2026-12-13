//! Disk writes share one bounded FIFO, separate from the authoritative tick, holding ten seconds of
//! play. If disk falls further behind than that, the run being written ends where it got to and
//! the next one starts, once the writer has caught up, from the state at that tick: a run never
//! has missing ticks and gameplay never waits for disk. A writer that fails (an I/O error) stops
//! recording for the rest of the session.
//! The content nodes a snapshot names are taken with it on the simulation thread (their Arcs,
//! no copy) and written beside it by the worker.
use integra_host::{JournalTick, RecordedTick, Recorder, RunStart, content_of};
use integra_kernel::content::{ContentHash, Node};
use integra_kernel::{ActorId, Game, Partition, Snapshot, StateHash, TickInput};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{SyncSender, TrySendError, sync_channel},
};
use std::thread::{self, JoinHandle};

/// How much play the queue holds, in seconds.
const QUEUE_SECONDS: usize = 10;
const NOTE: &str = "integra-server session";

enum Work {
    Tick(RecordedTick),
    Account(String),
    /// A line of the run's kept episodes (`episodes`), and that episode's chronicle.
    Episode {
        id: u64,
        line: String,
        chronicle: Vec<String>,
    },
    Finish(u64, Snapshot, Vec<(ContentHash, Node)>),
}

/// One run being written: the queue into its writer, and the writer.
struct Segment {
    tx: SyncSender<Work>,
    worker: JoinHandle<()>,
    /// Set by the writer when it stops on an error (it has said why).
    failed: Arc<AtomicBool>,
}

pub struct Recording {
    /// Where the partition's first run this session goes; later ones go beside it ([`run_dir`]).
    base: PathBuf,
    /// The run being written (or, while `writing` is `None`, the last one).
    dir: PathBuf,
    writing: Option<Segment>,
    /// A writer that fell behind, still finishing its run before the next one starts.
    draining: Option<Segment>,
    /// For good: a writer failed.
    stopped: bool,
    /// The last tick handed to a writer.
    last: u64,
    /// Every account line so far, so that each run says who played whom.
    accounts: Vec<String>,
    snapshot_every: u64,
    queue: usize,
}

impl Recording {
    /// Record `start` as a run of the partition recorded under `base`: in `base` itself if it is
    /// its first, beside it if it was recorded before (hosted again after it was let go,
    /// [`run_dir`]).
    pub fn start<G: Game>(base: &Path, start: &Partition<G>, seed: u64) -> io::Result<Self> {
        let snapshot_every = integra_host::snapshot_every::<G>();
        let dir = run_dir(base, start.tick());
        // The first run is created here, so a directory it cannot use is refused at startup.
        let recorder = Recorder::create(&dir, start, (start.tick() == 0).then_some(seed), snapshot_every, NOTE)?;
        let accounts = open_accounts(&dir)?;
        let queue = QUEUE_SECONDS * G::TICK_HZ as usize;
        let writing = spawn::<G>(name_of(base), queue, move || Ok((recorder, accounts)))?;
        Ok(Self {
            base: base.into(),
            dir,
            writing: Some(writing),
            draining: None,
            stopped: false,
            last: start.tick(),
            accounts: Vec::new(),
            snapshot_every,
            queue,
        })
    }
    /// The run being written, if one is.
    pub fn dir(&self) -> Option<&Path> {
        self.writing.is_some().then_some(self.dir.as_path())
    }
    fn name(&self) -> String {
        name_of(&self.base)
    }
    fn submit(&mut self, work: Work) -> bool {
        let Some(segment) = &self.writing else { return false };
        match segment.tx.try_send(work) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                eprintln!(
                    "integra-server: recording of `{}` paused after tick {}: the disk writer fell {QUEUE_SECONDS} s \
                     behind ({} ends there); a new run starts once it catches up",
                    self.name(),
                    self.last,
                    self.dir.display()
                );
                self.draining = self.writing.take();
                false
            }
            // The writer stopped on an error and has said so.
            Err(TrySendError::Disconnected(_)) => {
                self.writing = None;
                self.stopped = true;
                false
            }
        }
    }
    /// `actor` is `account`'s, playing its character `character` (by name), from `tick`.
    pub fn account(&mut self, tick: u64, actor: ActorId, account: &str, character: &str) {
        let line =
            serde_json::json!({"tick":tick,"actor":actor,"account":account,"character":character}).to_string();
        self.accounts.push(line.clone());
        self.submit(Work::Account(line));
    }
    /// Keep episode `id` with the run being written (a line of its `episodes.jsonl`), after the
    /// ticks it replays from, and what happened in it (`Observed::chronicler`'s lines, written to
    /// `episodes/<id>.jsonl` first). False if no run is being written.
    pub fn episode(&mut self, id: u64, line: String, chronicle: Vec<String>) -> bool {
        self.submit(Work::Episode { id, line, chronicle })
    }
    /// Whether a run is being written, so that the tick that just made `at` is recorded
    /// ([`Recording::record`]). While none is (its writer fell behind), the next one starts here
    /// once the last has finished, from `at`.
    pub fn ready<G: Game>(&mut self, at: &Partition<G>) -> bool {
        if self.writing.is_none() {
            self.resume(at);
            return false;
        }
        true
    }
    /// Record the tick `input` stepped to `after`, whose state hash is `hash`, into the run being
    /// written ([`Recording::ready`]). With `journal`, the same tick for a stored world's journal
    /// is handed back (`RecordedTick::journal_tick`: the input's bytes and the hash, taken once
    /// for both).
    pub fn record<G: Game>(
        &mut self,
        input: &TickInput<G::Command>,
        after: &Partition<G>,
        hash: StateHash,
        journal: bool,
    ) -> Option<JournalTick> {
        match Recorder::capture(input, after, hash, self.snapshot_every) {
            Ok(frame) => {
                let journaled = journal.then(|| frame.journal_tick());
                if self.submit(Work::Tick(frame)) {
                    self.last = after.tick();
                }
                journaled
            }
            Err(e) => {
                self.writing = None;
                self.stopped = true;
                eprintln!("integra-server: recording of `{}` stopped: {e}", self.name());
                None
            }
        }
    }
    /// After a writer fell behind: once it has finished its run, start the next one at `at`.
    fn resume<G: Game>(&mut self, at: &Partition<G>) {
        if self.stopped {
            return;
        }
        let Some(draining) = self.draining.take_if(|d| d.worker.is_finished()) else { return };
        let _ = draining.worker.join();
        if draining.failed.load(Ordering::Relaxed) {
            self.stopped = true;
            return;
        }
        let start = RunStart::of(at, None, self.snapshot_every, NOTE);
        let dir = run_dir(&self.base, start.tick());
        let accounts = self.accounts.clone();
        let into = dir.clone();
        match spawn::<G>(self.name(), self.queue, move || {
            let recorder = Recorder::create_from(&into, start)?;
            let mut log = open_accounts(&into)?;
            for line in accounts {
                writeln!(log, "{line}")?;
            }
            Ok((recorder, log))
        }) {
            Ok(segment) => {
                eprintln!(
                    "integra-server: recording of `{}` resumed in {} (ticks {}..={} were not recorded)",
                    self.name(),
                    dir.display(),
                    self.last + 1,
                    at.tick()
                );
                self.writing = Some(segment);
                self.dir = dir;
                self.last = at.tick();
            }
            Err(e) => {
                self.stopped = true;
                eprintln!("integra-server: recording of `{}` stopped: {e}", self.name());
            }
        }
    }
    pub fn finish<G: Game>(mut self, last: &Partition<G>) {
        // Blocking drain is reserved for shutdown, after ticks have stopped.
        if let Some(segment) = self.writing.take() {
            let _ = segment.tx.send(Work::Finish(last.tick(), last.snapshot(), content_of(last)));
            drop(segment.tx);
            let _ = segment.worker.join();
        }
        if let Some(segment) = self.draining.take() {
            drop(segment.tx);
            let _ = segment.worker.join();
        }
    }
}

/// Where a run of the partition recorded under `base` that starts at `tick` goes: `base` for its
/// first; beside it as `<base>@<tick>` for each later one (resumed after its writer fell behind, or
/// hosted again after it was let go), numbered on (`<base>@<tick>-2`, …) should a run already start
/// there (let go and hosted again without stepping, as a vacant partition does not).
fn run_dir(base: &Path, tick: u64) -> PathBuf {
    let later = std::iter::once(format!("@{tick}")).chain((2u64..).map(|n| format!("@{tick}-{n}")));
    std::iter::once(String::new())
        .chain(later)
        .map(|suffix| {
            let mut dir = base.as_os_str().to_owned();
            dir.push(suffix);
            PathBuf::from(dir)
        })
        .find(|dir| !dir.exists())
        .expect("the names beside it never run out")
}

/// The partition a run directory is for, for messages.
fn name_of(dir: &Path) -> String {
    dir.file_name().map_or_else(|| dir.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn open_accounts(dir: &Path) -> io::Result<BufWriter<std::fs::File>> {
    Ok(BufWriter::new(std::fs::OpenOptions::new().create(true).append(true).open(dir.join("accounts.jsonl"))?))
}

/// A writer thread for one run, which `open` creates (on that thread).
fn spawn<G: Game>(
    name: String,
    queue: usize,
    open: impl FnOnce() -> io::Result<(Recorder, BufWriter<std::fs::File>)> + Send + 'static,
) -> io::Result<Segment> {
    let (tx, rx) = sync_channel(queue);
    let failed = Arc::new(AtomicBool::new(false));
    let flag = failed.clone();
    let worker = thread::Builder::new().name("recording".into()).spawn(move || {
        let result = (|| -> io::Result<()> {
            let (mut recorder, mut accounts) = open()?;
            let mut ticks = 0;
            while let Ok(work) = rx.recv() {
                match work {
                    Work::Tick(frame) => {
                        recorder.write_tick(frame)?;
                        ticks += 1;
                        if ticks % G::TICK_HZ == 0 {
                            recorder.flush()?;
                            accounts.flush()?;
                        }
                    }
                    Work::Account(line) => writeln!(accounts, "{line}")?,
                    Work::Episode { id, line, chronicle } => {
                        // What it replays from and what happened in it first, so a reader that
                        // finds it finds them.
                        recorder.flush()?;
                        if !chronicle.is_empty() {
                            let dir = recorder.dir().join(crate::episodes::CHRONICLES_DIR);
                            std::fs::create_dir_all(&dir)?;
                            let mut file = BufWriter::new(std::fs::File::create(dir.join(format!("{id}.jsonl")))?);
                            for line in &chronicle {
                                writeln!(file, "{line}")?;
                            }
                            file.flush()?;
                        }
                        let path = recorder.dir().join(crate::episodes::EPISODES_FILE);
                        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
                        writeln!(file, "{line}")?;
                    }
                    Work::Finish(tick, snapshot, content) => {
                        accounts.flush()?;
                        return recorder.finish_snapshot(tick, snapshot, content);
                    }
                }
            }
            accounts.flush()?;
            recorder.flush()
        })();
        if let Err(e) = result {
            flag.store(true, Ordering::Relaxed);
            // Dropping the queue here makes the next submission see the writer gone.
            drop(rx);
            eprintln!("integra-server: recording of `{name}` stopped: {e}");
        }
    })?;
    Ok(Segment { tx, worker, failed })
}
