use std::fmt;
use std::fs;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};

use integra_kernel::{ActorId, Game, Partition, SnapshotError, StateHash, TickInput};
use serde::Serialize;

use crate::diff::{WorldDiff, diff};
use crate::inputs::{Frames, Tail, replayable, snapshots};
use crate::record::{Manifest, Recorder, snapshot_path};

#[derive(Debug)]
pub enum RunError {
    Io(io::Error),
    Format(String),
    /// The run was recorded by a different build than this one (another format, game, schema or
    /// commit), or under other data.
    WrongBuild(String),
    Snapshot(SnapshotError),
    OutOfRange(String),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::Io(e) => write!(f, "{e}"),
            RunError::Format(e) => write!(f, "malformed run: {e}"),
            RunError::WrongBuild(e) => write!(f, "recorded by a different build: {e}"),
            RunError::Snapshot(e) => write!(f, "{e}"),
            RunError::OutOfRange(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for RunError {}

impl From<io::Error> for RunError {
    fn from(e: io::Error) -> Self {
        RunError::Io(e)
    }
}

impl From<SnapshotError> for RunError {
    fn from(e: SnapshotError) -> Self {
        RunError::Snapshot(e)
    }
}

/// A recorded run, loaded for replay, inspection and forking.
pub struct Run<G: Game> {
    pub dir: PathBuf,
    pub manifest: Manifest,
    /// `inputs[i]` is the input of tick `start_tick + i`.
    pub inputs: Vec<TickInput<G::Command>>,
    /// `(tick, hash)`: the state hash once the world reached `tick`.
    pub hashes: Vec<(u64, StateHash)>,
    /// Ticks that have a snapshot on disk, ascending, as the run's index lists them.
    pub snapshots: Vec<u64>,
}

/// The outcome of re-running a recording and comparing every state hash.
#[derive(Debug, Clone, Serialize)]
pub struct Verification {
    pub ok: bool,
    pub from_tick: u64,
    pub to_tick: u64,
    pub ticks_checked: u64,
    /// The first tick whose replayed state differs from the recording.
    pub first_divergence: Option<u64>,
    pub final_hash: StateHash,
    /// What diverged, when something did: the replayed world compared with the first snapshot
    /// the recording kept at or after `first_divergence`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub divergence: Option<Divergence>,
}

/// What a diverging replay got wrong, as seen at a recorded snapshot.
#[derive(Debug, Clone, Serialize)]
pub struct Divergence {
    /// The tick of the snapshot compared with (the replay is stepped on to it), `None` when the
    /// recording kept none at or after the divergence.
    pub compared_at: Option<u64>,
    #[serde(flatten)]
    pub diff: WorldDiff,
    /// Anything the comparison could not say in `diverged`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl<G: Game> Run<G> {
    /// The run in `dir`, read whole, if this build can replay it ([`replayable`]): a run that is
    /// written (one still being written is a [`Tape`](crate::Tape)'s), so an input or an index
    /// line that ends early is an error.
    pub fn open(dir: &Path) -> Result<Self, RunError> {
        let manifest = replayable::<G>(dir)?;
        let file = BufReader::new(fs::File::open(dir.join("inputs.log"))?);
        let mut frames = Frames::new(file, 0, manifest.start_tick, Tail::Finished)?;
        let mut inputs = Vec::new();
        while let Some(input) = frames.next()? {
            inputs.push(input);
        }

        let hashes = fs::read(dir.join("hashes.log"))?
            .as_chunks::<16>()
            .0
            .iter()
            .map(|c| {
                let tick = u64::from_le_bytes(c[..8].try_into().expect("8 bytes"));
                (tick, StateHash(u64::from_le_bytes(c[8..].try_into().expect("8 bytes"))))
            })
            .collect();

        // What the snapshots name, before any is restored.
        crate::content_files::load_nodes(&dir.join(crate::content_files::CONTENT_DIR))
            .map_err(|e| RunError::Format(format!("content: {e}")))?;

        let snapshots =
            snapshots(dir, manifest.start_tick, Tail::Finished)?.into_iter().map(|(tick, _)| tick).collect();

        Ok(Run { dir: dir.to_path_buf(), manifest, inputs, hashes, snapshots })
    }

    pub fn start_tick(&self) -> u64 {
        self.manifest.start_tick
    }

    /// The tick the world reaches after the last recorded input.
    pub fn end_tick(&self) -> u64 {
        self.start_tick() + self.inputs.len() as u64
    }

    /// The world at `tick`: the nearest snapshot at or before it, then the recorded inputs.
    pub fn state_at(&self, tick: u64) -> Result<Partition<G>, RunError> {
        if tick < self.start_tick() || tick > self.end_tick() {
            return Err(RunError::OutOfRange(format!(
                "tick {tick} is outside this run ({}..={})",
                self.start_tick(),
                self.end_tick()
            )));
        }
        let from =
            *self.snapshots.iter().rev().find(|&&t| t <= tick).ok_or_else(|| RunError::Format("no snapshot".into()))?;
        let mut partition = Partition::<G>::from_snapshot(&fs::read(snapshot_path(&self.dir, from))?)?;
        for input in &self.inputs[(from - self.start_tick()) as usize..(tick - self.start_tick()) as usize] {
            partition.step(input);
        }
        Ok(partition)
    }

    /// Replay from the first snapshot and compare every recorded state hash, up to `until`.
    pub fn verify(&self, until: Option<u64>) -> Result<Verification, RunError> {
        let to_tick = until.unwrap_or(self.end_tick()).min(self.end_tick());
        let mut partition = self.state_at(self.start_tick())?;
        let mut checked = 0;
        let mut first_divergence = None;
        let mut hashes = self.hashes.iter().peekable();
        while partition.tick() < to_tick {
            partition.step(&self.inputs[(partition.tick() - self.start_tick()) as usize]);
            while hashes.next_if(|(t, _)| *t < partition.tick()).is_some() {}
            if let Some(&&(t, recorded)) = hashes.peek()
                && t == partition.tick()
            {
                checked += 1;
                if recorded != partition.hash() {
                    first_divergence = Some(t);
                    break;
                }
            }
        }
        let divergence = match first_divergence {
            Some(tick) => Some(self.divergence(partition.clone(), tick)?),
            None => None,
        };
        Ok(Verification {
            ok: first_divergence.is_none() && checked > 0,
            from_tick: self.start_tick(),
            to_tick: partition.tick(),
            ticks_checked: checked,
            first_divergence,
            final_hash: partition.hash(),
            divergence,
        })
    }

    /// Step a replay that diverged at `tick` on to the next recorded snapshot and compare.
    fn divergence(&self, mut replayed: Partition<G>, tick: u64) -> Result<Divergence, RunError> {
        let Some(&at) = self.snapshots.iter().find(|&&t| t >= tick) else {
            return Ok(Divergence {
                compared_at: None,
                diff: WorldDiff::default(),
                note: Some(format!("the recording kept no snapshot at or after tick {tick} to compare with")),
            });
        };
        while replayed.tick() < at {
            replayed.step(&self.inputs[(replayed.tick() - self.start_tick()) as usize]);
        }
        let recorded = Partition::<G>::from_snapshot(&fs::read(snapshot_path(&self.dir, at))?)?;
        let diff = diff(recorded.world(), replayed.world());
        let note = diff.is_empty().then(|| {
            "no component differs: the difference is in state the JSON view does not show (such as \
             the entity id counter)"
                .to_string()
        });
        Ok(Divergence { compared_at: Some(at), diff, note })
    }
}

/// Continue a partition for `ticks` with the game's bot in every actor's seat.
///
/// This is how a fork goes on after it diverges from its recording: recorded human inputs were
/// reactions to the original world, so replaying them open-loop into a changed world is
/// meaningless; bots react to the world they are actually in.
pub fn continue_with_bots<G: Game>(
    partition: &mut Partition<G>,
    seed: u64,
    ticks: u64,
    mut recorder: Option<&mut Recorder>,
) -> io::Result<()> {
    let actors: Vec<ActorId> = G::last_commands(partition.world()).into_iter().map(|c| c.actor).collect();
    let mut bots: Vec<_> = actors.iter().map(|&a| (a, G::bot(a, seed ^ partition.tick()))).collect();
    for _ in 0..ticks {
        let mut input = TickInput::new(partition.tick());
        for (actor, bot) in &mut bots {
            input.set_command(*actor, bot.think(partition.world(), *actor));
        }
        partition.step(&input);
        if let Some(r) = recorder.as_deref_mut() {
            r.record(&input, partition)?;
        }
    }
    Ok(())
}
