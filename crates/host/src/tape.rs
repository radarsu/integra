//! A recorded run read while it may still be being written: a replay that starts at any
//! snapshot and reads the inputs after it as far as the disk holds them.
//!
//! [`Run`](crate::Run) reads a finished run whole into memory; a server's run lasts as long as
//! the server does, and a screening wants a few minutes of it, soon after they happened. A tape
//! reads `index.log` to find where a snapshot's tick starts in `inputs.log`, seeks there, and
//! reads one input at a time, as [`Run`](crate::Run) reads them (`inputs`), but live: an input
//! the writer has not flushed whole yet is not there yet, [`Tape::next_input`] says so, and a
//! later call finds it.

use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};

use integra_kernel::{Game, Partition, TickInput};

use crate::content_files::{CONTENT_DIR, load_nodes};
use crate::inputs::{Frames, Tail, replayable, snapshots};
use crate::record::{Manifest, snapshot_path};
use crate::run::RunError;

pub struct Tape<G: Game> {
    dir: PathBuf,
    manifest: Manifest,
    inputs: Frames<BufReader<File>>,
    _game: std::marker::PhantomData<fn() -> G>,
}

impl<G: Game> Tape<G> {
    /// The run in `dir`, if this build can replay it ([`replayable`]), positioned at its start.
    pub fn open(dir: &Path) -> Result<Self, RunError> {
        let manifest = replayable::<G>(dir)?;
        let file = BufReader::new(File::open(dir.join("inputs.log"))?);
        let inputs = Frames::new(file, 0, manifest.start_tick, Tail::Live)?;
        Ok(Tape { dir: dir.to_path_buf(), manifest, inputs, _game: std::marker::PhantomData })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The tick the next input from [`Tape::next_input`] is for.
    pub fn tick(&self) -> u64 {
        self.inputs.tick()
    }

    /// The world at the last snapshot written at or before `tick`, with the content it names kept
    /// first; the tape reads on from there. A tick before the run's start is out of its range.
    pub fn seek(&mut self, tick: u64) -> Result<Partition<G>, RunError> {
        let start = self.manifest.start_tick;
        if tick < start {
            return Err(RunError::OutOfRange(format!("tick {tick} is before this run, which starts at {start}")));
        }
        let index = snapshots(&self.dir, start, Tail::Live)?;
        let &(at, offset) = index.iter().rev().find(|&&(t, _)| t <= tick).expect("the index starts at the run's start");
        load_nodes(&self.dir.join(CONTENT_DIR)).map_err(|e| RunError::Format(format!("content: {e}")))?;
        let partition = Partition::<G>::from_snapshot(&fs::read(snapshot_path(&self.dir, at))?)?;
        if partition.tick() != at {
            return Err(RunError::Format(format!("the snapshot of tick {at} holds tick {}", partition.tick())));
        }
        let file = BufReader::new(File::open(self.dir.join("inputs.log"))?);
        self.inputs = Frames::new(file, offset, at, Tail::Live)?;
        Ok(partition)
    }

    /// The next input, or `None` if the disk does not hold it whole yet.
    pub fn next_input(&mut self) -> Result<Option<TickInput<G::Command>>, RunError> {
        self.inputs.next()
    }
}
