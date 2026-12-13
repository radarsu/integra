//! # integra-abilities
//!
//! What an actor does with its abilities, as deterministic rules any game can host: **moves as
//! data** ([`moves`]: phases, hit windows, cancels, input buffers, charges, root motion, cues and
//! the graph of follow-ups that makes a combo), the **timeline** that plays one ([`timeline`]: a
//! plain-data record of which move, which phase and since when, and the pure step that runs it),
//! and **cooldowns and charges** ([`ability`]: whether an ability may be used, input latches,
//! sustained lifetimes). It is the engine half of a fighting game's frame data and of an action
//! game's ability system (startup, active and recovery; cancel windows; an input buffer; hold to
//! charge; tags that grant and block), shaped for a world that is replayed and predicted:
//!
//! - **All of it is the host's state.** A [`Timeline`] (and a [`Struck`] hit registry) is
//!   `bytemuck::Pod`, kept in the host's own components; a [`Moveset`] is read-only data, parsed
//!   from the host's files ([`Moveset::parse`]). Nothing here keeps anything between calls.
//! - **Phases are stored facts.** A timeline stores the tick its move began and the tick its phase
//!   did, and the phase's resolved length: a client draws a blow from those, never by working
//!   timings out again from countdowns.
//! - **Deterministic.** Integer ticks throughout; durations scaled by a tempo with exact integer
//!   rounding ([`moves::rate`]); one step a tick in the host's system order.
//! - **Names are the host's.** Tags, inputs and tempo channels are the host's words
//!   ([`Vocabulary`]); a hit carries the host's own data beside its shape and knock. What a hit
//!   does, what a tag means and what a cue shows are the host's: this crate says *when*.
//!
//! A move as a file writes it (the host's vocabulary: `primary`/`secondary` inputs, a `startup`
//! and a `gap` tempo, a `striking` tag):
//!
//! ```json
//! { "name": "cut",
//!   "phases": [ { "name": "startup", "ticks": { "ticks": 12, "tempo": "startup" }, "tags": ["striking"] },
//!               { "name": "recovery", "ticks": { "ticks": 36, "tempo": "gap" } } ],
//!   "hits": [ { "at": { "phase": "startup", "end": 0 }, "shape": { "sector": { "reach": 1.0, "spread": 1.0 } },
//!               "push": 0.45, "side": 1.0 } ],
//!   "cancel": { "phase": "recovery", "from": { "ticks": 8, "tempo": "gap" } },
//!   "buffer": { "from": { "phase": "startup", "share": 0.5 }, "near": 10 },
//!   "carry": { "travel": 1.15, "pace": [[0.0, 4.0], [1.0, 2.0], [2.0, 0.2]] },
//!   "then": { "primary": "backcut", "secondary": "ascend" } }
//! ```
//!
//! It lands on its 12th tick (the last of its startup), may be cut short by its string's next
//! move 8 ticks into its recovery, keeps a press for that move from halfway through its startup,
//! carries its actor 1.15 m on its pace, and leads to `backcut` or `ascend` by the input pressed
//! while its string goes on ([`Moveset::link`]).

#![forbid(unsafe_code)]

pub mod ability;
pub mod moves;
pub mod timeline;

pub use ability::{Binding, Definition, Runtime, Tick, Trigger, cool, cool_except_ammo, cooldown_step, resolve, sustain};
pub use moves::{
    Anchor, Branch, Buffer, Carry, Charge, Cue, Duration, Hit, Hold, Knock, Move, MoveId, Moveset, Offset, Pace,
    Phase, Rated, Shape, Tempo, Vocabulary, rate, run,
};
pub use timeline::{Press, Step, Struck, Timeline};

#[cfg(test)]
mod tests;
