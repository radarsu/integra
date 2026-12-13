//! A recording read back: its input log and its snapshot index, read one way by [`Run`](crate::Run)
//! (a run whole) and [`Tape`](crate::Tape) (a run that may still be being written), and whether
//! this build can replay it at all ([`replayable`]).
//!
//! A recording may be read while its writer is still at it (a server's screening of a past
//! episode), so a reader says which it expects ([`Tail`]): of a finished run, a frame or an index
//! line that ends early is an error; of a live one, it is not written whole yet, and a later read
//! finds it. A frame longer than [`MAX_FRAME`] is corruption either way, refused before anything
//! is allocated for it.

use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use integra_kernel::{Game, TickInput};
use serde::de::DeserializeOwned;

use crate::record::{FORMAT, Manifest};
use crate::run::RunError;

/// The most bytes one input frame may hold: far more than any tick's input (every actor's
/// command, and a tick's events and ops); a length past it is corruption, not an input.
pub(crate) const MAX_FRAME: u32 = 64 << 20;

/// What a reader makes of a tail that is not whole: a frame of `inputs.log`, a line of
/// `index.log`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tail {
    /// The run is written: the tail is truncated, an error.
    Finished,
    /// The run may still be being written: the tail is not there yet.
    Live,
}

/// Whether this build can replay the run in `dir`, and its manifest if it can: the same format,
/// game and schema, the same commit (`integra_host::commit`: replays expire with the build that
/// recorded them, so one recorded by another is refused with the command that opens it with
/// that one), and, when both are known, the same game data.
pub fn replayable<G: Game>(dir: &Path) -> Result<Manifest, RunError> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(dir.join("manifest.json"))?)
        .map_err(|e| RunError::Format(format!("manifest.json: {e}")))?;
    let open_with = || crate::open_with(manifest.commit.as_deref(), &format!("replay {}", dir.display()));
    if manifest.format != FORMAT {
        return Err(RunError::WrongBuild(format!(
            "run format {} (this build reads {FORMAT}); {}",
            manifest.format,
            open_with()
        )));
    }
    let schema = format!("{:016x}", G::schema().fingerprint());
    if manifest.game != G::NAME || manifest.schema != schema {
        return Err(RunError::WrongBuild(format!(
            "run is {} schema {}, this build is {} schema {schema}; {}",
            manifest.game,
            manifest.schema,
            G::NAME,
            open_with()
        )));
    }
    if manifest.commit.as_deref() != crate::commit() {
        return Err(RunError::WrongBuild(format!(
            "run was recorded by commit {}, this build is {}; {}",
            manifest.commit.as_deref().unwrap_or("unknown"),
            crate::commit().unwrap_or("unknown"),
            open_with()
        )));
    }
    if let (Some(recorded), Some(current)) = (&manifest.data, crate::record::data_fingerprint())
        && *recorded != current
    {
        return Err(RunError::WrongBuild(format!(
            "run was played by game data {recorded}, this process has data {current}; replay it with the data it was \
             played by"
        )));
    }
    Ok(manifest)
}

/// `inputs.log` read from a frame on: one input at a time, each for the tick after the one
/// before.
pub(crate) struct Frames<R> {
    reader: R,
    /// Where the next frame starts, and the tick its input is for.
    offset: u64,
    next: u64,
    tail: Tail,
}

impl<R: Read + Seek> Frames<R> {
    /// The frames of `reader` from the one at `offset`, which is the input of `tick`.
    pub(crate) fn new(mut reader: R, offset: u64, tick: u64, tail: Tail) -> io::Result<Self> {
        reader.seek(SeekFrom::Start(offset))?;
        Ok(Frames { reader, offset, next: tick, tail })
    }

    /// The tick the next input is for.
    pub(crate) fn tick(&self) -> u64 {
        self.next
    }

    /// The next input; `None` at the end of the log (of a live run, also when the next frame is
    /// not written whole yet: it is read again from its start next time).
    pub(crate) fn next<C: DeserializeOwned>(&mut self) -> Result<Option<TickInput<C>>, RunError> {
        let mut len = [0u8; 4];
        match self.fill(&mut len)? {
            0 => return Ok(None),
            4 => {}
            _ => return self.partial(),
        }
        let len = u32::from_le_bytes(len);
        if len > MAX_FRAME {
            return Err(RunError::Format(format!(
                "inputs.log has a frame of {len} bytes at byte {}, more than any input ({MAX_FRAME})",
                self.offset
            )));
        }
        let mut frame = vec![0u8; len as usize];
        if self.fill(&mut frame)? < frame.len() {
            return self.partial();
        }
        let input: TickInput<C> =
            postcard::from_bytes(&frame).map_err(|e| RunError::Format(format!("inputs.log: {e}")))?;
        if input.tick != self.next {
            return Err(RunError::Format(format!(
                "inputs.log has tick {} where {} was expected",
                input.tick, self.next
            )));
        }
        self.offset += 4 + len as u64;
        self.next += 1;
        Ok(Some(input))
    }

    /// A frame that ends early: of a live run not written whole yet (read again from its start
    /// next time), of a finished one truncated.
    fn partial<T>(&mut self) -> Result<Option<T>, RunError> {
        match self.tail {
            Tail::Live => {
                self.reader.seek(SeekFrom::Start(self.offset))?;
                Ok(None)
            }
            Tail::Finished => Err(RunError::Format(format!("inputs.log is truncated after tick {}", self.next))),
        }
    }

    /// Fill `buf` as far as the reader has bytes: how many it got.
    fn fill(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut filled = 0;
        while filled < buf.len() {
            match self.reader.read(&mut buf[filled..])? {
                0 => break,
                n => filled += n,
            }
        }
        Ok(filled)
    }
}

/// `index.log` of the run in `dir`, which starts at `start`: `(tick, offset)` for every snapshot
/// written, ascending, each tick once: the tick, and where its input starts in `inputs.log`.
/// Every tick listed has its snapshot whole on disk (it is written, whole, before its line).
pub(crate) fn snapshots(dir: &Path, start: u64, tail: Tail) -> Result<Vec<(u64, u64)>, RunError> {
    let bytes = fs::read(dir.join("index.log"))?;
    let (lines, rest) = bytes.as_chunks::<16>();
    if !rest.is_empty() && tail == Tail::Finished {
        return Err(RunError::Format("index.log is truncated".into()));
    }
    let mut index: Vec<(u64, u64)> = Vec::with_capacity(lines.len());
    for line in lines {
        let tick = u64::from_le_bytes(line[..8].try_into().expect("8 bytes"));
        let offset = u64::from_le_bytes(line[8..].try_into().expect("8 bytes"));
        if tick < start || index.last().is_some_and(|&(t, o)| tick < t || offset < o) {
            return Err(RunError::Format(format!("index.log names tick {tick} at byte {offset} out of order")));
        }
        if index.last().is_none_or(|&(t, _)| t != tick) {
            index.push((tick, offset));
        }
    }
    if index.first().is_none_or(|&(t, _)| t != start) {
        return Err(RunError::Format(format!("index.log names no snapshot of the run's start, tick {start}")));
    }
    Ok(index)
}
