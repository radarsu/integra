//! **Departing**: an actor the rules send to another partition, kept as world state until a driver
//! moves it.
//!
//! The rules decide a move inside a tick (a gate walked through, a match made, a journey asked
//! for); a driver hosting several partitions carries it out after the tick
//! ([`Hosting::departures`](crate::Hosting::departures)): it ends the actor's seat here and joins it
//! there, handing over what the rules wrote for its arrival. What was decided is world state like
//! anything else the rules write, so a replay, a fork and a snapshot decide the same: a
//! [`Departing`] on the entity that goes, written by [`World::depart`] with the actor, the
//! partition it goes to by name, what to hand over on arrival and the tick it was sent in. Every
//! feature that sends someone away writes one; none keeps a flag of its own, and the default
//! `Hosting::departures` reports every one sent in the last tick ([`departures`]), so no game
//! gathers its features' reports by hand.
//!
//! **It stays** until its entity goes (the driver moved the actor: its seat here ended, and the
//! rules let go of its entity), so the rules read "is leaving" from it (`world.has::<Departing>(e)`)
//! for as long as the actor is still here: a departure that has not happened yet (an instance
//! being built for it) or did not happen (a destination the driver does not host, which leaves
//! the actor where it is). How long the rules wait before taking such an actor's next departure is
//! theirs ([`Departing::waited`]). Sending the actor again replaces it.
//!
//! A game whose rules send actors elsewhere registers [`Departing`] like any component of its own
//! (`rules.component::<Departing>(view)`), with the view its clients need of it (whether a body
//! they see is on its way out); a game that never does leaves it out, and reports nobody leaving.

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

use crate::component::Component;
use crate::hosting::Departure;
use crate::id::{ActorId, EntityId};
use crate::mail::Address;
use crate::world::World;

/// An actor on its way to another partition (see the [module docs](self)), on the entity that
/// goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Departing {
    /// The tick it was sent in: [`Hosting::departures`](crate::Hosting::departures) reports it
    /// once that tick is over.
    pub tick: u64,
    /// Handed to the destination in the actor's join ([`Departure::arrival`]). Never 0.
    pub arrival: u64,
    /// The actor that goes.
    pub actor: ActorId,
    /// Nothing: keeps the component free of padding (`Pod`).
    pub unused: u32,
    /// The partition it goes to, by name.
    pub to: Address,
}

impl Component for Departing {
    const NAME: &'static str = "integra.Departing";
}

impl Departing {
    /// How many ticks have gone by since it was sent, at a world's tick `now` (the tick a system
    /// runs in): 0 in the tick that sent it, 1 in the next (the first the driver could have moved
    /// the actor by), and so on.
    pub fn waited(&self, now: u64) -> u64 {
        now.saturating_sub(self.tick + u64::from(crate::fault!("kernel.departing_waited_off_by_one")))
    }

    /// The departure a driver carries out.
    pub fn departure(&self) -> Departure {
        Departure { actor: self.actor, to: self.to.as_str().to_string(), arrival: self.arrival }
    }
}

/// Every actor the tick `world` last stepped sent elsewhere ([`World::depart`]), by entity: what
/// [`Hosting::departures`](crate::Hosting::departures) is unless a game says otherwise. None in a
/// world whose schema has no [`Departing`].
pub fn departures(world: &World) -> Vec<Departure> {
    if world.schema().index_of_name(Departing::NAME).is_none() {
        return Vec::new();
    }
    let Some(sent) = world.tick().checked_sub(1) else { return Vec::new() };
    world.iter::<Departing>().filter(|(_, d)| d.tick == sent).map(|(_, d)| d.departure()).collect()
}

impl World {
    /// Send `actor`, whose entity is `entity`, to the partition named `to` (at most
    /// [`Address::LEN`] bytes) when this tick is over, with `arrival` (never 0) handed over in
    /// its join there: a [`Departing`] on `entity`, replacing one it had (see
    /// [`departing`](self)). Panics if `entity` is not alive, if the schema has no `Departing`,
    /// on a name too long and on an arrival of 0: each a programming error.
    pub fn depart(&mut self, entity: EntityId, actor: ActorId, to: &str, arrival: u64) {
        assert!(arrival != 0, "a departure to `{to}` hands over arrival 0, which is a fresh join's");
        let tick = self.tick();
        self.insert(entity, Departing { tick, arrival, actor, unused: 0, to: Address::new(to) });
    }
}
