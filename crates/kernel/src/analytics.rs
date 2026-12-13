//! Facts: what a game tells its analytics happened (a welcome step done, a player beaten far from
//! home, a battle won), for the people who study how the game is played, never for a rule or a
//! client.
//!
//! A rule emits a [`Fact`] with [`World::emit`](crate::World::emit), like any signal: it is the
//! tick's output, not state, so it is outside snapshots, state hashes and the prediction's
//! comparison, and a replay of a recording emits the same ones. A fact is a **private** signal
//! ([`Signal::PRIVATE`]): drivers take it out before anything is sent to a client
//! ([`Signals::without_private`](crate::Signals::without_private)), so a client never learns of
//! one, and a client predicting the rules emits them only to drop them.
//!
//! A fact is plain numbers: its kind (an index into the game's catalog, [`Observed::facts`]), the
//! identity it is about (whose record it is: `Event::Join`'s identity, never zero), the entity, and
//! up to [`FACT_VALUES`] values the kind names ([`FactKind::fields`]). A server joins the identity
//! to the account playing it, the partition and the build, and hands it to its analytics, which
//! never holds the simulation up (`integra_analytics`).
//!
//! Beside facts a game may say where its players are ([`Observed::whereabouts`]): a server asks
//! every few seconds, after a tick and outside it, for the heatmaps of where people go, fight,
//! get stuck and quit.
//!
//! [`Observed::facts`]: crate::Observed::facts
//! [`Observed::whereabouts`]: crate::Observed::whereabouts

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

use crate::id::EntityId;
use crate::signal::Signal;

/// How many values a fact carries.
pub const FACT_VALUES: usize = 6;

/// Something that happened, for analytics (see the [module docs](self)).
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Pod, Zeroable, Serialize, Deserialize)]
pub struct Fact {
    /// Its kind: the [`FactKind::id`] of one of the game's catalog.
    pub kind: u32,
    pub _pad: u32,
    /// Whose it is: the identity whose record the player is (never zero: bots have no facts).
    pub identity: u64,
    /// The entity it is about.
    pub entity: EntityId,
    /// What its kind names ([`FactKind::fields`]), the rest zero.
    pub values: [i64; FACT_VALUES],
}

impl Signal for Fact {
    const NAME: &'static str = "integra.Fact";
    const PRIVATE: bool = true;

    fn parties(&self) -> [EntityId; 2] {
        [self.entity, EntityId::NONE]
    }
}

/// One kind of fact a game emits: its number, its name (`welcome_step`), and what its values are
/// (`["step", "coins", "xp"]`), the names an event's properties are written under.
#[derive(Clone, Copy, Debug)]
pub struct FactKind {
    pub id: u32,
    pub name: &'static str,
    pub fields: &'static [&'static str],
}

impl FactKind {
    /// `fact`'s values by name, as JSON (each named field: unnamed ones are dropped).
    pub fn properties(&self, fact: &Fact) -> serde_json::Map<String, serde_json::Value> {
        self.fields.iter().zip(fact.values).map(|(name, value)| ((*name).to_owned(), value.into())).collect()
    }
}

/// Where one player is, as a game tells it ([`Observed::whereabouts`](crate::Observed::whereabouts)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Whereabouts {
    /// Whose (the identity, as [`Fact::identity`]).
    pub identity: u64,
    pub position: [f32; 3],
    /// What the game says they are doing, as bits it names in its catalog (`fighting`, `jailed`).
    pub doing: u32,
    /// How far from home, in roads (0 at home), as the game counts it; negative when it has none.
    pub away: i32,
}
