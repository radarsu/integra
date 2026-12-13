use hashbrown::HashSet;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use integra_kernel::content::{self, ContentHash, Node};
use integra_kernel::{Game, Partition, TickInput};

use crate::content_files::{CONTENT_DIR, write_nodes};
use serde::{Deserialize, Serialize};

/// The current recording format. Any change to the layout, or to what a recorded value means,
/// requires a new version. 9: `index.log`. 12: the state hashes of `hashes.log` are the
/// kernel's hash of section digests (`StateHash`), no longer a hash of the snapshot bytes whole.
pub(crate) const FORMAT: u32 = 12;

/// How often a recording keeps a snapshot, in seconds of play: what a replay, a seek or a fork
/// steps from at most this far.
pub const SNAPSHOT_SECONDS: u64 = 10;

/// [`SNAPSHOT_SECONDS`] in ticks of `G`: the `snapshot_every` a recording of it is made with.
pub fn snapshot_every<G: Game>() -> u64 {
    SNAPSHOT_SECONDS * G::TICK_HZ as u64
}

/// `manifest.json`: what a run is, so a reader can refuse a recording from a different build
/// instead of replaying it into nonsense.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub game: String,
    /// The schema fingerprint of the build that recorded it, as 16 hex digits.
    pub schema: String,
    /// The git commit of the build that recorded it (`-dirty` with uncommitted changes), `None`
    /// when unknown.
    #[serde(default)]
    pub commit: Option<String>,
    /// The fingerprint of the game's data it was played by (`integra_data::fingerprint`), as 16
    /// hex digits; `None` when the process had none.
    #[serde(default)]
    pub data: Option<String>,
    pub tick_hz: u32,
    /// The seed tick 0 was built from, when the run started at tick 0.
    pub seed: Option<u64>,
    pub start_tick: u64,
    pub snapshot_every: u64,
    /// Free text: what produced this run (a server session, a bot match, a fork of another run).
    pub note: String,
}

/// The fingerprint of the process's game data, as a manifest keeps it.
pub(crate) fn data_fingerprint() -> Option<String> {
    integra_data::fingerprint().map(|f| format!("{f:016x}"))
}

/// Writes a run directory:
///
/// ```text
/// manifest.json
/// inputs.log             one postcard TickInput per tick, each prefixed by its length (u32 LE)
/// hashes.log             (tick: u64 LE, state hash: u64 LE) after every tick
/// index.log              (tick: u64 LE, offset: u64 LE) for every snapshot: where the input of
///                        that tick starts in inputs.log, so a reader seeks to a snapshot's tick
///                        without reading the inputs before it ([`Tape`](crate::Tape))
/// snapshots/<tick>.snap  kernel snapshots: the start, every `snapshot_every` ticks, and the end
/// content/<hash>.bin     every content node a snapshot names (`Game::content`), written once,
///                        before the first snapshot naming it (format: `content_files`)
/// ```
pub struct Recorder {
    dir: PathBuf,
    inputs: BufWriter<File>,
    /// How many bytes `inputs` holds: where the next tick's input starts.
    inputs_len: u64,
    hashes: BufWriter<File>,
    index: BufWriter<File>,
    snapshot_every: u64,
    /// The content nodes this run holds already.
    written: HashSet<ContentHash>,
}

/// A completed tick prepared without I/O, transferable to an ordered writer thread.
pub struct RecordedTick {
    tick: u64,
    input: Vec<u8>,
    hash: integra_kernel::StateHash,
    snapshot: Option<integra_kernel::Snapshot>,
    /// With a snapshot: every content node it names (the Arcs, taken where the tick ran).
    content: Vec<(ContentHash, Node)>,
}

impl RecordedTick {
    /// The same tick for a stored world's journal ([`crate::Journal`]): the input bytes and the
    /// hash it already holds, so a server that records and journals hashes the world once.
    pub fn journal_tick(&self) -> crate::JournalTick {
        crate::JournalTick::new(self.tick - 1, self.hash, self.input.clone())
    }
}

/// What a new run starts from, taken without I/O: its manifest, the start snapshot and the content
/// nodes that snapshot names (their Arcs). [`Recorder::create_from`] writes it.
pub struct RunStart {
    manifest: Manifest,
    snapshot: integra_kernel::Snapshot,
    content: Vec<(ContentHash, Node)>,
}

impl RunStart {
    /// A run starting at `start`, `seed` being what tick 0 was built from (when it is tick 0).
    pub fn of<G: Game>(start: &Partition<G>, seed: Option<u64>, snapshot_every: u64, note: &str) -> RunStart {
        RunStart {
            manifest: Manifest {
                format: FORMAT,
                game: G::NAME.to_string(),
                schema: format!("{:016x}", start.world().schema().fingerprint()),
                commit: crate::commit().map(String::from),
                data: data_fingerprint(),
                tick_hz: G::TICK_HZ,
                seed,
                start_tick: start.tick(),
                snapshot_every: snapshot_every.max(1),
                note: note.to_string(),
            },
            snapshot: start.snapshot(),
            content: content_of(start),
        }
    }

    pub fn tick(&self) -> u64 {
        self.manifest.start_tick
    }
}

/// Every content node `partition`'s world names, children first.
pub fn content_of<G: Game>(partition: &Partition<G>) -> Vec<(ContentHash, Node)> {
    content::reachable(&G::content(partition.world()))
}

impl Recorder {
    /// Start recording `start` into a new directory (refuses to overwrite an existing run).
    pub fn create<G: Game>(
        dir: &Path,
        start: &Partition<G>,
        seed: Option<u64>,
        snapshot_every: u64,
        note: &str,
    ) -> io::Result<Recorder> {
        Self::create_from(dir, RunStart::of(start, seed, snapshot_every, note))
    }

    /// Start recording into a new directory from a start taken elsewhere ([`RunStart::of`]), so
    /// the writes can happen away from the thread that runs the partition.
    pub fn create_from(dir: &Path, start: RunStart) -> io::Result<Recorder> {
        if dir.join("manifest.json").exists() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} already holds a run", dir.display())));
        }
        fs::create_dir_all(dir.join("snapshots"))?;
        let RunStart { manifest, snapshot, content } = start;
        fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&manifest)?)?;
        let mut recorder = Recorder {
            dir: dir.to_path_buf(),
            inputs: BufWriter::new(File::create(dir.join("inputs.log"))?),
            inputs_len: 0,
            hashes: BufWriter::new(File::create(dir.join("hashes.log"))?),
            index: BufWriter::new(File::create(dir.join("index.log"))?),
            snapshot_every: manifest.snapshot_every,
            written: HashSet::new(),
        };
        recorder.write_snapshot(manifest.start_tick, &snapshot, content)?;
        // Nothing precedes it in the inputs: a reader finds the run's start at once.
        recorder.index.flush()?;
        Ok(recorder)
    }

    /// A snapshot, after the content nodes it names that this run does not hold yet, written whole
    /// (renamed into place), and its line of the index (after the snapshot: a reader that finds
    /// the line finds the whole snapshot).
    fn write_snapshot(
        &mut self,
        tick: u64,
        snapshot: &integra_kernel::Snapshot,
        content: Vec<(ContentHash, Node)>,
    ) -> io::Result<()> {
        let new: Vec<_> = content.into_iter().filter(|(h, _)| !self.written.contains(h)).collect();
        write_nodes(&self.dir.join(CONTENT_DIR), &new)?;
        self.written.extend(new.iter().map(|(h, _)| *h));
        crate::backend::write_whole(&snapshot_path(&self.dir, tick), snapshot.as_bytes())?;
        self.index.write_all(&tick.to_le_bytes())?;
        self.index.write_all(&self.inputs_len.to_le_bytes())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Record one tick: the input that was applied and the partition it produced.
    pub fn record<G: Game>(&mut self, input: &TickInput<G::Command>, after: &Partition<G>) -> io::Result<()> {
        self.write_tick(Self::capture(input, after, after.hash(), self.snapshot_every)?)
    }

    /// The tick `input` stepped to `after`, whose state hash is `hash` (taken by the caller: a
    /// server times it apart, and takes it once for the recording and the journal).
    pub fn capture<G: Game>(
        input: &TickInput<G::Command>,
        after: &Partition<G>,
        hash: integra_kernel::StateHash,
        snapshot_every: u64,
    ) -> io::Result<RecordedTick> {
        let snapshot = after.tick().is_multiple_of(snapshot_every.max(1)).then(|| after.snapshot());
        Ok(RecordedTick {
            tick: after.tick(),
            input: postcard::to_allocvec(input).map_err(io::Error::other)?,
            hash,
            content: if snapshot.is_some() { content_of(after) } else { Vec::new() },
            snapshot,
        })
    }

    pub fn write_tick(&mut self, frame: RecordedTick) -> io::Result<()> {
        self.inputs.write_all(&(frame.input.len() as u32).to_le_bytes())?;
        self.inputs.write_all(&frame.input)?;
        self.inputs_len += 4 + frame.input.len() as u64;
        self.hashes.write_all(&frame.tick.to_le_bytes())?;
        self.hashes.write_all(&frame.hash.0.to_le_bytes())?;
        if let Some(snapshot) = frame.snapshot {
            self.write_snapshot(frame.tick, &snapshot, frame.content)?;
        }
        Ok(())
    }

    /// Flush, and write the final snapshot (taken elsewhere, with the content it names:
    /// [`content_of`]).
    pub fn finish_snapshot(
        mut self,
        tick: u64,
        snapshot: integra_kernel::Snapshot,
        content: Vec<(ContentHash, Node)>,
    ) -> io::Result<()> {
        self.flush()?;
        self.write_snapshot(tick, &snapshot, content)?;
        self.index.flush()
    }

    /// Everything written so far to the disk: the inputs before the index lines naming them.
    pub fn flush(&mut self) -> io::Result<()> {
        self.inputs.flush()?;
        self.hashes.flush()?;
        self.index.flush()
    }

    /// Flush, and snapshot the final state so tools can inspect the end without replaying.
    pub fn finish<G: Game>(mut self, last: &Partition<G>) -> io::Result<()> {
        self.flush()?;
        self.write_snapshot(last.tick(), &last.snapshot(), content_of(last))?;
        self.index.flush()
    }
}

pub(crate) fn snapshot_path(dir: &Path, tick: u64) -> PathBuf {
    dir.join("snapshots").join(format!("{tick:010}.snap"))
}
