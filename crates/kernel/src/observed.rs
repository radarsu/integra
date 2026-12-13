//! **Observation**: what drivers that watch a game's play rather than take part ask of it. Episodes
//! ([`Observed::episodes`]: a fight, a race, a match) are stretches of a partition's play the game
//! calls worth watching, which a driver lets others watch live, a while behind, or replays from
//! its recording afterwards (a server's screenings: [`Observed::spectator`],
//! [`Observed::watching`], [`Observed::overview`]); a [`Chronicler`] writes down what happens in
//! them for whoever studies one afterwards; an [`Auditor`] reviews a recording for anti-cheat.
//!
//! None of these run inside the simulation, and every method has a default: a game nobody
//! watches implements `Observed` empty.

use crate::game::Game;
use crate::id::ActorId;
use crate::input::TickInput;
use crate::snapshot::Snapshot;
use crate::world::World;
use serde::Serialize;

/// What drivers that watch a game's play ask of it: see the [module docs](self).
pub trait Observed: Game {
    /// An anti-cheat auditor for recordings (`integra audit`): it sees every recorded tick and
    /// reports what looks wrong per actor. The default: none.
    fn auditor() -> Option<Box<dyn Auditor<Self::Command>>> {
        None
    }

    /// A chronicler of the game's episodes ([`Chronicler`]): a server runs one beside every
    /// partition it records and writes each kept episode's lines with it
    /// (`episodes/<id>.jsonl`); `integra episode` reads them, or replays a recording through one.
    /// The default: none.
    fn chronicler() -> Option<Box<dyn Chronicler>> {
        None
    }

    /// The episodes going on in `world` now, each with everyone taking part so far. A driver
    /// reads this every few ticks: an episode it no longer lists has ended, at its
    /// [`Episode::last`]. Must depend on nothing but `world`. The default: none.
    fn episodes(_world: &World) -> Vec<Episode> {
        Vec::new()
    }

    /// Whether `actor` may watch an episode from where it stands in `world` (a spectators'
    /// place, say), and if so, its side ([`Participant::side`]): live, a watcher sees through the
    /// eyes of a participant of its own side when there is one. Must depend on nothing but its
    /// arguments. The default: anyone, anywhere, of side 0.
    fn spectator(_world: &World, _actor: ActorId) -> Result<u64, String> {
        Ok(0)
    }

    /// How episodes are screened ([`Watching`]): how far behind the live play a live watcher
    /// sees, and how much before and after an episode a replay shows. Must depend on nothing but
    /// the game's data (`integra_data`: a server's, its clients' and a replay's alike). The
    /// default: live as it happens, nothing around a replay.
    fn watching() -> Watching {
        Watching::default()
    }

    /// The kinds of [`Fact`](crate::Fact) the rules emit, for analytics to name them
    /// ([`crate::analytics`]). The default: none.
    fn facts() -> &'static [crate::FactKind] {
        &[]
    }

    /// Where every player in `world` is now, for analytics' heatmaps ([`crate::analytics`]): a
    /// driver asks every few seconds, after a tick, never during one. Must depend on nothing but
    /// `world`. The default: nobody.
    fn whereabouts(_world: &World) -> Vec<crate::Whereabouts> {
        Vec::new()
    }

    /// What someone watching `world` after the fact may see of it: everything any player could
    /// have seen, from anywhere, without what nobody may ever be sent (the random generator's
    /// state, a kept moment). What a replay shows. Must depend on nothing but `world`. The default:
    /// the whole world.
    fn overview(world: &World) -> Snapshot {
        world.snapshot()
    }
}

/// Reviews a recorded run tick by tick, for anti-cheat: the server already refuses anything the
/// rules forbid, so what is left to catch is play that is legal but not human (aim that snaps
/// onto targets, shots at players the shooter could not see).
pub trait Auditor<C>: Send {
    /// `world` is the full state before `input` was applied.
    fn observe(&mut self, world: &World, input: &TickInput<C>);
    /// What was found, per actor (JSON, for agents and tools).
    fn report(&self) -> serde_json::Value;
}

/// Writes down what happens in a partition's episodes ([`Observed::episodes`]: a fight, a race), tick
/// by tick, for whoever studies one afterwards: a person, an agent tuning the game. It reads the
/// worlds the simulation made and changes nothing, so a driver may run one beside the play (a
/// server keeps each kept episode's chronicle with its recording) or replay a recording through
/// one later and get the same lines.
pub trait Chronicler: Send {
    /// `world` just after a tick: what happened in it, as lines of the episodes they belong to.
    fn observe(&mut self, world: &World, chronicle: &mut Chronicle);
    /// What one episode's lines (in order) come to: the totals and rates a study starts from.
    fn summarize(&self, lines: &[serde_json::Value]) -> serde_json::Value;
}

/// The lines a [`Chronicler`] wrote, by episode ([`Episode::id`]), until a driver takes them.
#[derive(Default)]
pub struct Chronicle {
    episodes: std::collections::BTreeMap<u64, Vec<(u64, String)>>,
}

impl Chronicle {
    /// A line of `episode`'s, at `tick`.
    pub fn write(&mut self, episode: u64, tick: u64, line: serde_json::Value) {
        self.episodes.entry(episode).or_default().push((tick, line.to_string()));
    }

    /// Episode `from` became part of `into` (two fights joined): its lines are `into`'s, in tick
    /// order with the others.
    pub fn merge(&mut self, from: u64, into: u64) {
        if from == into {
            return;
        }
        let Some(moved) = self.episodes.remove(&from) else { return };
        let lines = self.episodes.entry(into).or_default();
        lines.extend(moved);
        lines.sort_by_key(|(tick, _)| *tick);
    }

    /// `episode`'s lines so far, in order; it is forgotten.
    pub fn take(&mut self, episode: u64) -> Vec<String> {
        self.episodes.remove(&episode).unwrap_or_default().into_iter().map(|(_, line)| line).collect()
    }

    /// Forget every episode `keep` says no to (those over, never to be kept).
    pub fn retain(&mut self, keep: impl Fn(u64) -> bool) {
        self.episodes.retain(|episode, _| keep(*episode));
    }
}

/// A stretch of a partition's play worth watching ([`Observed::episodes`]): a fight, a race, a match.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Episode {
    /// Which, in this partition: never another episode's while the world goes on.
    pub id: u64,
    /// The tick it began.
    pub started: u64,
    /// The last tick anything happened in it: where it ends once it is no longer listed.
    pub last: u64,
    /// Everyone taking part, or who has while it lasted and is still in the world.
    pub participants: Vec<Participant>,
    /// Whether it is worth keeping once it is over (a replay to list), by the game's rules.
    pub keep: bool,
    /// Whether it stands out among the others (listed first to everyone).
    pub notable: bool,
    /// What the game says of it, for people choosing what to watch: JSON only the game's
    /// clients read.
    pub about: String,
}

/// Someone taking part in an [`Episode`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Participant {
    pub actor: ActorId,
    /// As in [`Event::Join`](crate::Event): 0 for nobody in particular (a bot).
    pub identity: u64,
    /// The name people know them by.
    pub name: String,
    /// Which side they are of (a team, a home): a live watcher sees through the eyes of someone
    /// of its own side ([`Observed::spectator`]) when anyone of it takes part.
    pub side: u64,
}

/// How episodes are screened ([`Observed::watching`]), in ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Watching {
    /// How far behind the live play a live watcher sees: what keeps watching from telling a
    /// participant anything in time to use it.
    pub delay: u64,
    /// How much a replay shows before an episode began, and after it ended.
    pub lead: u64,
    pub tail: u64,
}
