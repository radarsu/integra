//! # integra-kernel
//!
//! The deterministic core every other part of integra is built on. A game is a pure state
//! transition:
//!
//! ```text
//! world(t+1) = schedule(world(t), input(t))
//! ```
//!
//! The kernel holds that line by construction, through a handful of invariants:
//!
//! 1. **All simulation state lives in the [`World`].** Components and resources are the only
//!    state; systems are plain functions with nowhere else to keep any. Resources are components
//!    of the reserved [`EntityId::WORLD`] entity, so they snapshot, hash and inspect like
//!    everything else.
//! 2. **State is plain data.** A component is a fixed-layout [`bytemuck::Pod`] value with a stable
//!    schema name and version. A snapshot is therefore a byte copy, a fork is a clone, and a state
//!    hash is a hash of those bytes, column by column (so a world rehashes only the columns that
//!    changed: [`StateHash`]).
//! 3. **State is canonical.** Iteration and snapshots sort by [`EntityId`], and ids are never reused, so
//!    the same logical world always produces the same bytes, whatever history led to it.
//! 4. **Order is total.** A [`Schedule`] runs its systems in the order they were added, every tick,
//!    on one thread. Adding parallelism later must stay observationally identical to that order.
//!    A game made of [`Plugin`]s places each system by what it runs after or before, and
//!    [`Rules`] resolves that to one total order, the same in every build.
//! 5. **Nothing comes from outside except the [`TickInput`].** The kernel has no clock, no I/O, no
//!    threads and no ambient randomness ([`Random`] is a resource seeded at tick 0). Joins,
//!    leaves, actor commands, operators' tools ([`tool`]), what other partitions sent and the
//!    time a driver says it is ([`Event`]) all arrive as data, which is what makes a run
//!    replayable from its input log.
//!
//! What a tick does that is only to be shown (an explosion, a blow, words) is not state either:
//! the rules emit it as a [`Signal`] ([`World::emit`], see [`signal`]), outside snapshots and
//! hashes, holding no entity id, and gone with the next step. A replay emits the same ones.
//! What is only the edge of some state (a flag set, a mood changed) the rules emit as signals too,
//! through an [`Edge`] registered with the schema: shown each entity whose component changed over a
//! step, it says what to emit, so presentation never finds an edge by comparing frames ([`edge`]).
//! Why a rule decided what it did is no state either: it says so in words where it decides
//! ([`World::note`]), heard only by a sink a tool attaches to a partition, and read by no rule
//! ([`notes`]): in play, a note is one branch.
//!
//! Change is tracked, not state: every column of a world carries a stamp that any change to it
//! replaces ([`World::column_stamp`]), so what is built from a world (a client's view, a kept
//! prediction, a restore from the next state) can redo only what changed since (see
//! [`snapshot`](crate::Snapshot) and [`Sections`]). Stamps are never in a snapshot or a hash.
//!
//! What rules work out from a world and would rather keep than work out again is not state
//! either, and is kept with the world it was worked out from, not with the thread that stepped
//! it ([`World::derived`], see [`derived`]): a world is stepped by whichever thread is free.
//!
//! Who may be sent what is declared, not listed: every component is registered with a [`View`]
//! policy (always sent, sent only while its entity is in sight, sent only to its owner, never sent),
//! so a game's view redacts an entity to what is always sent, and keeps what is owner-only to the
//! one viewer its relation names, without a list of its own to keep up ([`view`]).
//!
//! A [`Partition`] is the unit everything else (servers, replays, forks, agent tools) operates on:
//! one world plus its schedule, with `step`, `snapshot`, `restore`, `fork`, `hash` and `inspect`.

#![forbid(unsafe_code)]

pub mod analytics;
pub mod closure;
pub mod ask;
pub mod bytes;
mod column;
mod component;
pub mod content;
pub mod def;
pub mod departing;
pub mod derived;
pub mod edge;
mod document;
mod game;
mod id;
mod input;
mod inspect;
pub mod mail;
pub mod math;
pub mod memo;
pub mod notes;
pub mod observed;
mod plugin;
pub mod presenter;
mod query;
mod random;
mod ranks;
pub mod hosting;
mod schedule;
pub mod setting;
pub mod signal;
mod snapshot;
pub mod table;
mod text;
pub mod tool;
pub mod toolkit;
pub mod view;
mod view_cache;
mod world;
pub mod words;

pub use ask::{Answered, Ask, Asked, Sent};
pub use component::{Component, ComponentInfo, Schema, SchemaBuilder};
pub use closure::{Curator, Needed, Needs};
pub use def::{Def, DefId, Definition, Defs, Draft, Library, Provenance};
pub use derived::{Columns, Keyed};
pub use game::{Bot, Command, Game, Partition, ReplicationView};
pub use id::{ActorId, EntityId};
pub use input::{ActorCommand, Event, Origin, Profile, Record, TickInput};
pub use memo::Memo;
pub use notes::{Note, Noter, Notes};
pub use inspect::{Filter, set_at};
pub use analytics::{FACT_VALUES, Fact, FactKind, Whereabouts};
pub use observed::{Auditor, Chronicle, Chronicler, Episode, Observed, Participant, Watching};
pub use plugin::{DefFiles, Definitions, Follow, Placement, Placing, Plugin, Rules, Unordered, order};
pub use presenter::{
    Backdrop, Fall, Footing, Landmark, Meeting, Pattern, Presenter, Rgb, SceneryBox, UiImage, Weathering,
    WeatheringPatch,
};
pub use random::Random;
pub use hosting::{Admission, Charter, Departure, Epoch, Hosting, Instance, LIVE_DATA_TOOL, Listed, Message};
pub use departing::Departing;
pub use schedule::{AnyOf, Guard, Schedule, StepCosts, System, SystemCost, SystemFn};
pub use schedule::{WriteAudit, Written};
pub use edge::{Edge, EdgeInfo, Emits};
pub use setting::{Setting, SettingFile};
pub use signal::{Signal, SignalError, SignalInfo, SignalKey, SignalRef, Signals};
pub use snapshot::{Differences, Sections, Snapshot, SnapshotError, StateHash, Subset};
pub use table::{Table, TableInfo, Tables};
pub use text::Text;
pub use tool::{Args, Op, Param, Suggest, Tool, ToolFn};
pub use toolkit::Toolkit;
pub use view::{Owners, Ownership, Redaction, Rewrites, Shown, View};
pub use view_cache::{SectionMark, ViewCache};
pub use world::{Iter, Join, Lookup, World};

/// Re-exported so games derive `Pod`/`Zeroable` and `Serialize`/`Deserialize` against the same
/// versions the kernel uses.
pub use bytemuck;
pub use serde;
pub use serde_json;
/// A planted fault, `false` outside the faults build (`integra_math::fault`, docs/architecture/faults.md).
pub use integra_math::fault;
