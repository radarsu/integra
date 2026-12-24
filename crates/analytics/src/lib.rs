//! Player analytics, written beside the play and never in its way
//! (`docs/architecture/analytics.md`).
//!
//! A driver (the game server) makes one [`Sink`] and hands it every [`Event`] with
//! [`Sink::offer`]: a `try_send` into a bounded queue, and nothing else. A full queue drops the
//! event and counts it ([`Stats::dropped`]); nothing waits, nothing is retried. One thread of the
//! sink's own (`analytics`) takes the events, turns each into a JSON line and appends it to the
//! file of its UTC day:
//!
//! ```text
//! <dir>/raw/<YYYY-MM-DD>/<node>-<started ms>.jsonl
//! ```
//!
//! flushing at least every [`FLUSH_EVERY`]. A write that fails (a full disk, a permission) is said
//! once on stderr and ends the thread: the sink is [`failed`](Stats::failed) from then on, every
//! later event is dropped, and the driver goes on as if nothing happened. That is the one place
//! an error is swallowed on purpose: analytics is never worth a player's game.
//!
//! What the simulation thread pays per event is the [`Event`] itself: a rule's fact keeps its
//! numbers and the names its kind gives them ([`Props::Named`]) and becomes JSON on the writer.

use std::borrow::Cow;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

/// How many events wait for the writer before more are dropped.
pub const QUEUE: usize = 32_768;
/// The longest a written event waits in the writer's buffer before reaching the file.
pub const FLUSH_EVERY: Duration = Duration::from_secs(1);

/// Who said it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// The server itself: sessions, travel, whereabouts.
    Server,
    /// The game's rules: a `Fact`.
    Rules,
    /// A player's browser.
    Client,
    /// The recordings, replayed afterwards by a game's analytics program.
    Mined,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Server => "server",
            Source::Rules => "rules",
            Source::Client => "client",
            Source::Mined => "mined",
        }
    }
}

/// An event's own fields.
#[derive(Clone, Debug, PartialEq)]
pub enum Props {
    None,
    /// Numbers, under the names their kind gives them (a fact's), as many as there are names.
    Named(&'static [&'static str], [i64; 6]),
    Json(Map<String, Value>),
}

/// One thing that happened (see `docs/architecture/analytics.md`, *An event*).
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// When, Unix milliseconds.
    pub t: u64,
    pub src: Source,
    pub kind: Cow<'static, str>,
    pub account: Option<u64>,
    pub character: Option<u64>,
    pub partition: Option<Arc<str>>,
    /// A browser's random id, and its page load's.
    pub device: Option<String>,
    pub page: Option<String>,
    pub props: Props,
}

impl Event {
    /// `kind` from `src`, now, about nobody yet.
    pub fn new(src: Source, kind: impl Into<Cow<'static, str>>) -> Event {
        Event {
            t: now_ms(),
            src,
            kind: kind.into(),
            account: None,
            character: None,
            partition: None,
            device: None,
            page: None,
            props: Props::None,
        }
    }

    pub fn account(mut self, account: u64) -> Event {
        self.account = Some(account);
        self
    }

    pub fn character(mut self, character: u64) -> Event {
        self.character = Some(character);
        self
    }

    pub fn partition(mut self, partition: Arc<str>) -> Event {
        self.partition = Some(partition);
        self
    }

    pub fn props(mut self, props: Map<String, Value>) -> Event {
        self.props = Props::Json(props);
        self
    }

    /// Its line: the JSON object `docs/architecture/analytics.md` describes, `build` and `node`
    /// the writer's.
    pub fn line(&self, build: &str, node: &str) -> String {
        let props = match &self.props {
            Props::None => Map::new(),
            Props::Named(names, values) => names.iter().zip(values).map(|(n, v)| ((*n).to_owned(), (*v).into())).collect(),
            Props::Json(map) => map.clone(),
        };
        let line = serde_json::json!({
            "t": self.t,
            "day": day(self.t),
            "src": self.src.name(),
            "kind": self.kind,
            "build": build,
            "node": node,
            "account": self.account,
            "character": self.character,
            "partition": self.partition.as_deref(),
            "device": self.device,
            "page": self.page,
            "props": props,
        });
        line.to_string()
    }
}

/// How the sink is doing (the server's `/api/status`, and a line of its own every minute).
#[derive(Default, Debug)]
pub struct Stats {
    offered: AtomicU64,
    written: AtomicU64,
    dropped: AtomicU64,
    failed: AtomicBool,
}

impl Stats {
    /// Taken and not written yet.
    pub fn queued(&self) -> u64 {
        let offered = self.offered.load(Ordering::Relaxed);
        offered.saturating_sub(self.written() + self.dropped())
    }

    /// In their files.
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Relaxed)
    }

    /// Dropped: the queue was full, the writer had failed, or analytics is off.
    pub fn dropped(&self) -> u64 {
        if self.failed() {
            // All it did not write is lost: what it had taken, what still waited, what came after.
            return self.offered.load(Ordering::Relaxed).saturating_sub(self.written());
        }
        self.dropped.load(Ordering::Relaxed)
    }

    /// Whether the writer stopped on an error: every event is dropped from then on.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    pub fn json(&self) -> Value {
        serde_json::json!({
            "queued": self.queued(),
            "written": self.written(),
            "dropped": self.dropped(),
            "failed": self.failed(),
        })
    }
}

/// Where events go, and as whom (see the [crate docs](self)).
#[derive(Clone)]
pub struct Sink {
    tx: Option<SyncSender<Event>>,
    stats: Arc<Stats>,
}

/// What a sink writes as.
pub struct Config {
    /// The analytics directory: events go under its `raw/`.
    pub dir: PathBuf,
    /// The server writing (its files are its own: several write the same days).
    pub node: String,
    /// The build (its commit).
    pub build: String,
    /// How many events may wait ([`QUEUE`]).
    pub queue: usize,
}

impl Sink {
    /// Analytics off: every event is dropped.
    pub fn off() -> Sink {
        Sink { tx: None, stats: Arc::default() }
    }

    /// Writing as `config` says, on a thread of its own. Fails only if the thread cannot start.
    pub fn start(config: Config) -> io::Result<(Sink, JoinHandle<()>)> {
        let (tx, rx) = sync_channel(config.queue);
        let stats = Arc::new(Stats::default());
        let writer = Writer {
            raw: config.dir.join("raw"),
            file_name: format!("{}-{}.jsonl", safe(&config.node), now_ms()),
            build: config.build,
            node: config.node,
            stats: stats.clone(),
            open: None,
            unflushed: 0,
        };
        let handle = thread::Builder::new().name("analytics".into()).spawn(move || writer.run(rx))?;
        Ok((Sink { tx: Some(tx), stats }, handle))
    }

    /// Hand `event` to the writer, or drop it: never waits.
    pub fn offer(&self, event: Event) {
        self.stats.offered.fetch_add(1, Ordering::Relaxed);
        let Some(tx) = &self.tx else {
            self.stats.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if let Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) = tx.try_send(event) {
            self.stats.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Whether events are written at all (on, and the writer has not failed): what a caller may
    /// ask before making one that costs anything to make.
    pub fn on(&self) -> bool {
        self.tx.is_some() && !self.stats.failed()
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }
}

/// The writer thread's own.
struct Writer {
    raw: PathBuf,
    file_name: String,
    build: String,
    node: String,
    stats: Arc<Stats>,
    /// The day being written, and its file.
    open: Option<(String, BufWriter<File>)>,
    /// Events written to it since it was last flushed.
    unflushed: u64,
}

impl Writer {
    fn run(mut self, rx: Receiver<Event>) {
        if let Err(e) = self.serve(&rx) {
            self.stats.failed.store(true, Ordering::Relaxed);
            eprintln!("integra-analytics: stopped, every later event is dropped: {e}");
        }
    }

    fn serve(&mut self, rx: &Receiver<Event>) -> io::Result<()> {
        let mut dirty = false;
        loop {
            match rx.recv_timeout(FLUSH_EVERY) {
                Ok(event) => {
                    self.write(&event)?;
                    dirty = true;
                    // Take what else waits before flushing once for all of it.
                    while let Ok(event) = rx.try_recv() {
                        self.write(&event)?;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return self.flush(),
            }
            if dirty {
                self.flush()?;
                dirty = false;
            }
        }
    }

    fn write(&mut self, event: &Event) -> io::Result<()> {
        let today = day(event.t);
        if self.open.as_ref().is_none_or(|(day, _)| *day != today) {
            self.flush()?;
            let dir = self.raw.join(&today);
            fs::create_dir_all(&dir)?;
            let file = OpenOptions::new().create(true).append(true).open(dir.join(&self.file_name))?;
            self.open = Some((today, BufWriter::new(file)));
        }
        let (_, file) = self.open.as_mut().expect("opened");
        let mut line = event.line(&self.build, &self.node);
        line.push('\n');
        file.write_all(line.as_bytes())?;
        self.unflushed += 1;
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some((_, file)) = &mut self.open {
            file.flush()?;
            self.stats.written.fetch_add(std::mem::take(&mut self.unflushed), Ordering::Relaxed);
        }
        Ok(())
    }
}

/// Now, Unix milliseconds.
pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The UTC day of Unix milliseconds `t`, `YYYY-MM-DD`.
pub fn day(t: u64) -> String {
    // Howard Hinnant's days-to-civil.
    let z = (t / 86_400_000) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// `name` as a file name may hold it.
fn safe(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

#[cfg(test)]
mod tests;
