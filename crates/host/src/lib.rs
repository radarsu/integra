//! # integra-host
//!
//! Everything needed to run a [`Partition`](integra_kernel::Partition) in the real world, except
//! sockets and clocks (the server owns those):
//!
//! - [`Authority`] decides what each tick's input is: it queues networked commands per actor,
//!   repeats the last one when a client is late, lets bots fill seats (behind a simulated
//!   [`Link`], if asked, so they play as networked players do), and records joins and leaves as
//!   events.
//! - [`Recorder`] writes a run to disk: a manifest, the input log, per-tick state hashes and
//!   periodic snapshots.
//! - [`Run`] reads one back: the state at any tick, verification that a replay reproduces every
//!   recorded hash, and forks that continue from any tick with bots in every seat.
//! - [`Run::why`] says why an entity did what it did at a moment of one: the run replayed with
//!   the rules' notes heard ([`why`], `integra_kernel::notes`).
//! - [`Tape`] reads one while it is still being written: from any snapshot on, one input at a
//!   time, as far as the disk holds them (a server's screening of a past episode). Both read
//!   the same way, and only a run [`replayable`] by this build.
//! - [`Store`] keeps a partition between runs and across the nodes of a fleet, in a [`Backend`]
//!   (a directory here, object storage in `integra-objects`), under the lease epoch of whoever
//!   holds it, with a [`Journal`] of every tick since its last snapshot so that a crash loses
//!   almost nothing.
//! - [`Pool`] is the worker threads a server's batches run on (partitions stepped side by side,
//!   views): made once, asleep between batches, woken only as the work warrants.
//! - [`Views`] builds every client's view of a state tick on it, byte for byte what building them
//!   one after another writes.
//! - [`Costs`] is the table of what a partition's tick costs, rule by rule, that every metered
//!   tick is put in ([`costs`]): the same one for a server's levels, a replayed run and a bench.
//! - [`set_commit`] says which build this is, so both can name the commit that wrote them.
//!
//! Recordings and stores keep the content nodes (`integra_kernel::content`) their snapshots name
//! beside them, in `content/` ([`content_files`]), and read them into the process's store before
//! restoring any snapshot.

mod authority;
mod backend;
pub mod content_files;
pub mod costs;
mod diff;
mod histogram;
mod inputs;
mod journal;
mod link;
mod pool;
mod record;
mod run;
mod stamp;
mod store;
mod tape;
#[cfg(test)]
mod tests;
mod views;
pub mod why;

pub use authority::{Authority, DEFINITIONS_GRACE_SECONDS, SeatCounts};
pub use backend::{Backend, LocalBackend};
pub use costs::Costs;
pub use diff::{WorldDiff, diff};
pub use histogram::Histogram;
pub use inputs::replayable;
pub use journal::{JOURNAL_FLUSH, Journal, JournalTick};
pub use link::Link;
pub use pool::{GRAIN, Pool, Ran, Site};
pub use record::{Manifest, RecordedTick, Recorder, RunStart, SNAPSHOT_SECONDS, content_of, snapshot_every};
pub use run::{Divergence, Run, RunError, Verification, continue_with_bots};
pub use stamp::{commit, open_with, set_commit};
pub use store::{Diverged, Loaded, Store, StoreError, StoreMeta, Stored};
pub use tape::Tape;
pub use views::{Built, Job, Views};
