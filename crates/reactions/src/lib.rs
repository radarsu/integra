//! # integra-reactions
//!
//! Systemic reactions as data. The world has a **field**, a grid over the ground whose cells hold
//! a surface (a material on the ground layer) and a cloud (a material on the air layer), and
//! **reactors**, entities that hold **statuses**. Actions apply **stimuli** to places; a table of
//! **rules** says what each stimulus does to each material and each status. Chain reactions are
//! not written anywhere: they emerge from rules whose outcomes are stimuli again (a material that
//! spreads one to its neighbours, a status that applies one under its bearer, a rule that emits
//! one where it fired).
//!
//! ```text
//! rules.json ─► Rules ─spawn─► world: Settings (resource) · tables Stimulus · Material · Status · Rule
//!                                          │ Defs::of (each tick: the tables shared, decoded once)
//!  game action ─► Application ─► apply ─┬─► cells (ground, air) ─┐ emit (chain, same tick)
//!                                       └─► entities' Statuses ──┘ signal ─► the game
//!  every tick ─► step: decay ─► spread to neighbours ─► contact (what bodies stand in) ─► statuses tick
//!  flooding rules ─► every connected cell of the same material, and whole regions (a lake) as Floods
//!  queries ─► influence (effects on a body) · Field::ground_at / air_at / blocks_line
//! ```
//!
//! The engine never knows what fire or water are. A game names its stimuli, materials, statuses,
//! tags and signals in its rule file, tells the field where its ground is ([`Host`]), lists its
//! reactors each tick, and decides what [`Effects`], tags and [`Signal`]s mean (damage, a slower
//! walk, an explosion).
//!
//! # Determinism
//!
//! Everything is world state (chunks of cells, statuses, the definitions: tables the world names
//! as content, `integra_kernel::table`), cells are visited in
//! coordinate order and entities in id order, spreading is decided from the field as it was
//! before any of it, only basic float operations and `floor` are used, and chance is a hash of
//! the cell and the tick rather than the world's generator, which clients are not sent. A client
//! stepping a world predicts every flame the server simulates.
//!
//! # Rule format
//!
//! Durations are ticks. Every object may carry a `"note"`; unknown fields are errors. Lists, not
//! maps: the order is the index the world refers to definitions by.
//!
//! ```json
//! {
//!   "name": "Elements",
//!   "cell": 0.5, "cloud_height": 2.6, "level_tolerance": 0.75, "chain_limit": 96,
//!   "tags": ["opaque", "stun"],
//!   "stimuli": [{ "name": "fire" }, { "name": "water" }, { "name": "blast", "fallback": "fire" }],
//!   "materials": [
//!     { "name": "water", "layer": "ground", "contact": "water" },
//!     { "name": "oil", "layer": "ground", "contact": "oil", "effects": { "move_scale": 0.7 } },
//!     { "name": "fire", "layer": "ground", "duration_ticks": 240, "contact": "fire", "leaves": "smoke",
//!       "emit": { "stimulus": "fire", "every_ticks": 12, "chance": 0.6 } },
//!     { "name": "smoke", "layer": "air", "duration_ticks": 480, "tags": ["opaque"] }
//!   ],
//!   "statuses": [
//!     { "name": "wet", "duration_ticks": 600 },
//!     { "name": "burning", "duration_ticks": 240, "effects": { "harm": 80 },
//!       "emit": { "stimulus": "fire", "every_ticks": 20 } }
//!   ],
//!   "field": [
//!     { "when": "fire", "on": "water", "clear": true, "air": "steam" },
//!     { "when": "fire", "on": "oil", "become": "fire", "duration_ticks": 600 },
//!     { "when": "water", "on": "nothing", "become": "water" },
//!     { "when": "blast", "on": "anything", "layer": "air", "clear": true }
//!   ],
//!   "entities": [
//!     { "when": "fire", "on": "wet", "remove": "wet", "stop": true },
//!     { "when": "fire", "add": "burning" }
//!   ],
//!   "game": { "anything the game keeps with its rules": true }
//! }
//! ```
//!
//! - **Stimuli** may name a `fallback`: where a stimulus has no rule of its own, its fallback's
//!   rules apply (an explosion acts as fire wherever nothing says otherwise).
//! - **Materials** fill the `ground` or the `air` layer. A material lasts `duration_ticks` (0: until
//!   changed), then becomes `decays_to` (or nothing) and, on the ground, `leaves` a cloud above.
//!   It applies `contact` to every reactor in it, every tick, and may `emit` a stimulus to its four
//!   neighbours (on its layer, at its level) every `every_ticks` with a `chance`, for its first
//!   `for_ticks` (0: all its life; a current is a front that passes, so it cannot bounce back and
//!   forth between two cells forever). Spreading runs through what cells hold, never through a
//!   base material (fire creeping along oil does not creep across a meadow). `effects` (harm,
//!   `move_scale`, `traction`) and `tags` are for the game; `look` is presentation. A `bare`
//!   material is a kind of ground a host's ground is made of (grass, rock, sand), never what a
//!   cell holds: rules may name it (`"when": "flame", "on": "grass"`), and where none for a
//!   stimulus does, the stimulus's rules for `nothing` apply; nothing touches a body standing on
//!   it, and `anything` does not match it.
//! - **Statuses** last `duration_ticks` (0: until removed); renewing one keeps the longer time
//!   left and credits the newer cause. One may `emit` a stimulus under its bearer. `effects`,
//!   `tags` and `look` as for materials.
//! - **Field rules** apply to one layer of a cell: `on` a material (its layer), on `nothing` or on
//!   `anything` (a material present; give `layer`, ground by default). The first rule for the
//!   stimulus that matches applies (else its fallback's): the layer may `become` a material (for
//!   its duration or `duration_ticks`) or `clear`, a ground rule may raise a cloud (`air`), and any
//!   rule may `emit` a stimulus within `radius` there and then (a chain reaction) and raise a
//!   `signal` with a `magnitude`. Where the ground has a base material (a lake is water) and no cell
//!   covers it, rules see the base material; `clear` never removes it. A rule `on` a material
//!   may `flood`: it then acts at once on everything connected to where it matched that holds
//!   the same material on that layer and level (every cell of a puddle or a cloud, and a whole
//!   region of ground, a lake, as one [`Flood`]): a current runs through all the water it
//!   touches, lake and puddles on its shore alike, and stops at dry ground.
//! - **Entity rules** apply to a reactor's statuses, in order: each whose `on` status it has (or
//!   with no `on`: always; `nothing`: no status at all) may `remove` one, `add` one (unless the
//!   reactor is immune), `emit` and `signal`; `stop` ends the list. The fallback's rules apply
//!   only if none of the stimulus's own did. [`Defs::statuses_from`] plays them out without a
//!   world: what stimuli would leave on a reactor.
//!
//! # Regions and floods
//!
//! A host may say which *region* each piece of ground belongs to ([`Ground::region`]: one lake,
//! one pond). A flooding rule that reaches a region's base material changes the whole region at
//! once, as a [`Flood`]: one small entity, however large the lake, read wherever the ground's
//! material matters (rules, contact, [`influence`]) in place of the base, and decaying like a
//! cell's material until it decays back into the base and drains away. A region is never walked
//! cell by cell; a flood visits at most [`FLOOD_LIMIT`] cells.
//!
//! # Levels and heights
//!
//! A cell remembers the height of the surface it lies on: a stimulus reaches the surface the
//! game's ground has under each cell at or below the application (`Host::ground`), so a puddle on a
//! platform stays there and the floor below is untouched. One cell holds one level: making
//! something on another level replaces what was there.
//!
//! # Where the ground is plain
//!
//! Contact asks what each reactor stands in, every tick: the surface a cell holds under it, else
//! the ground's own base there. Most ground is of nothing a body touches (a meadow, rock, a
//! floor), and asking for it is most of what contact costs. A host that can say so exactly, from
//! what it has at hand, says it for a whole rectangle ([`Host::plain`]): there contact reads the
//! field alone, and a reactor over plain ground with no chunk of cells under it is passed over
//! without a cell looked at. It is a shortcut for the same answer, never another answer: a host
//! that says nothing is asked for every cell, and the world steps to the same bytes.

#![forbid(unsafe_code)]

mod chunks;
mod field;
mod index;
mod react;
mod rules;
mod statuses;
mod veil;

pub use field::{CHUNK, Cell, Chunk, Clock, Coord, Field, Flood, centimetres, culprit, resolve};
pub use react::{
    Application, CONTACT_ABOVE, CONTACT_BELOW, FLOOD_LIMIT, Ground, Host, Influence, Lying, Reactor, Signal, apply,
    influence, merge, step, touched,
};
pub use rules::{
    Defs, Effects, MAX_DURATION, Material, Named, Ref, Rule, Rules, Settings, Status, Stimulus, fade_ticks, layer, on,
    scope,
};
pub use statuses::{Affliction, MAX_STATUSES, Statuses, has};
pub use veil::Veil;

use integra_kernel::SchemaBuilder;
use integra_kernel::View;

/// Add the reactions to a game's schema: the settings and the definition tables, the field's
/// chunks and clock, and reactors' statuses.
pub fn register(schema: SchemaBuilder) -> SchemaBuilder {
    schema
        .component::<Settings>(View::Always)
        .table::<Stimulus>()
        .table::<Material>()
        .table::<Status>()
        .table::<Rule>()
        .component::<Chunk>(View::Always)
        .component::<Flood>(View::Always)
        .component::<Statuses>(View::InSight)
        .component::<Clock>(View::Always)
}

#[cfg(test)]
mod tests;
