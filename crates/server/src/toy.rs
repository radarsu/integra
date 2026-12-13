//! A game small enough to drive a server's partitions by hand: told what to do by messages
//! (`Server` tests send them straight into a partition) or by its players' commands ([`Press`]),
//! it calls someone home, marks its world, sends its last newcomer (or a player) to an instance,
//! relays to `sink`, counts every player's presses as their record, counts every tick anyone (a
//! bot too) is in it and credits that count to one character as its record every such tick (a
//! character who need not be there: [`TALLY`], `tally N`), and lists an episode on request
//! (`fight`, `peace`) or at a player's ([`FIGHT`], [`PEACE`]: the player its one participant,
//! the episode kept to replay), and says where its actors go soon (`soon N`, `later`). Its
//! places are founded by players (named as they ask, made their founder's home, and home to
//! whoever settles there: [`SETTLE`]); its own partition is [`SQUARE`].

use bytemuck::{Pod, Zeroable};
use integra_kernel::{
    ActorCommand, ActorId, Admission, Bot, Charter, Departure, Episode, Event, Game, Hosting, Instance, Listed,
    Message, Observed, Participant, Record, Schedule, Schema, TickInput, Toolkit, View, Watching, World,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A player's command: `buttons` [`PRESS`] (its record counts one more), [`GO`] (it goes to
/// instance `arg`), [`RELAY`] (its partition tells `sink` `arg`), [`TALLY`] (its partition's count
/// of ticks is credited to it from now on, whether it stays or not), [`SETTLE`] (its partition
/// calls it home from now on, beside its founder), else nothing. A command acts
/// once, when it differs from the player's last (the server repeats a late one).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
pub struct Press {
    pub buttons: u32,
    pub arg: u32,
}

pub const PRESS: u32 = 1;
pub const GO: u32 = 2;
pub const RELAY: u32 = 3;
pub const TALLY: u32 = 4;
/// The player starts a fight it takes part in (an episode, kept once over), and ends it.
pub const FIGHT: u32 = 5;
pub const PEACE: u32 = 6;
pub const SETTLE: u32 = 7;
/// How episodes are screened: how many ticks behind a live watcher sees, and how many a replay
/// shows before and after.
pub const WATCHING: Watching = Watching { delay: 5, lead: 2, tail: 5 };
/// What a player sent through a [`GO`] hands over to where it arrives.
pub const ARRIVAL: u64 = 7;
/// The players the toy keeps a record for at once.
const SEATS: usize = 4;

/// Everything the toy keeps, a resource of its world.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
pub struct State {
    /// What `mark N` set.
    pub mark: u64,
    /// The identity it calls home (`home N`, `away`), 0 for none.
    pub home: u64,
    /// Those it calls home besides ([`SETTLE`]), 0 for a free slot.
    pub settled: [u64; SEATS],
    /// Where its last newcomer goes this tick ([`instance_name`] of this less one), 0 for nowhere.
    pub depart: u64,
    /// The last actor that joined.
    pub newcomer: u64,
    /// What it tells `sink` this tick (`relay N`), 0 for nothing.
    pub relay: u64,
    /// What `sink` heard, in order: each relay a decimal digit after the last.
    pub heard: u64,
    /// Whether it lists an episode (`fight`, `peace`), which fight it is (ids count up), the tick
    /// it began, and the actor (plus one; 0: nobody) and identity taking part.
    pub fighting: u64,
    pub fights: u64,
    pub fight_started: u64,
    pub fighter: u64,
    pub fighter_identity: u64,
    /// What the last actor that joined was handed over (`Event::Join::arrival`).
    pub arrival: u64,
    /// Each player seated: its actor (plus one; 0: a free seat), identity, record (presses) and
    /// last command (buttons and arg).
    pub actors: [u64; SEATS],
    pub identities: [u64; SEATS],
    pub presses: [u64; SEATS],
    pub last: [u64; SEATS],
    /// The seats whose record changed this tick, a bit each.
    pub changed: u64,
    /// How many actors (bots too) are in it.
    pub present: u64,
    /// The ticks it stepped with anyone in it.
    pub counter: u64,
    /// The identity `counter` is credited to as its record, every tick it counts (0: nobody).
    pub tally: u64,
    /// The instances it says its actors go to soon (`soon N`, `later`: `Hosting::soon`), each
    /// [`instance_name`] of this less one, 0 for a free slot.
    pub soon: [u64; SEATS],
}

impl integra_kernel::Component for State {
    const NAME: &'static str = "toy.State";
}

/// The partition every relay goes to.
pub const SINK: &str = "sink";
/// The toy's level instances and founded places are built from.
pub const LEVEL: &str = "field";
/// The toy's own partition (and the level it is built from).
pub const SQUARE: &str = "square";

/// The instance `go N` sends to: kept from 100 on, a battle below.
pub fn instance_name(n: u64) -> String {
    if n >= 100 { format!("kept-{n}") } else { format!("battle-{n}") }
}

pub struct Toy;

struct Idle;

impl Bot<Press> for Idle {
    fn think(&mut self, _: &World, _: ActorId) -> Press {
        Press::default()
    }
}

fn rules(world: &mut World, input: &TickInput<Press>) {
    let world_tick = world.tick();
    let state = world.resource_mut::<State>();
    state.depart = 0;
    state.relay = 0;
    state.changed = 0;
    for event in &input.events {
        match event {
            Event::Join { actor, identity, arrival, record, .. } => {
                state.present += 1;
                state.newcomer = actor.0 as u64;
                state.arrival = *arrival;
                if *identity != 0
                    && let Some(seat) = state.actors.iter().position(|&a| a == 0)
                {
                    state.actors[seat] = actor.0 as u64 + 1;
                    state.identities[seat] = *identity;
                    state.presses[seat] = record.0.as_slice().try_into().map_or(0, u64::from_le_bytes);
                    state.last[seat] = 0;
                }
            }
            Event::Leave(actor) => {
                state.present = state.present.saturating_sub(1);
                if let Some(seat) = state.actors.iter().position(|&a| a == actor.0 as u64 + 1) {
                    state.actors[seat] = 0;
                }
            }
            Event::Message { body, .. } => {
                let text = String::from_utf8_lossy(body);
                let mut words = text.split(' ');
                let (word, n) = (words.next().unwrap_or(""), words.next().and_then(|n| n.parse::<u64>().ok()));
                match (word, n) {
                    ("mark", Some(n)) => state.mark = n,
                    ("home", Some(n)) => state.home = n,
                    ("away", _) => state.home = 0,
                    ("go", Some(n)) => state.depart = n + 1,
                    ("relay", Some(n)) => state.relay = n,
                    ("heard", Some(n)) => state.heard = state.heard * 10 + n,
                    ("tally", Some(n)) => state.tally = n,
                    ("soon", Some(n)) => {
                        if let Some(slot) = state.soon.iter_mut().find(|s| **s == 0) {
                            *slot = n + 1;
                        }
                    }
                    ("later", _) => state.soon = [0; SEATS],
                    ("fight", _) => {
                        (state.fighting, state.fights, state.fight_started, state.fighter) =
                            (1, state.fights + 1, world_tick, 0);
                    }
                    ("peace", _) => state.fighting = 0,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    for command in &input.commands {
        let Some(seat) = state.actors.iter().position(|&a| a == command.actor.0 as u64 + 1) else { continue };
        let Press { buttons, arg } = command.command;
        let now = (buttons as u64) << 32 | arg as u64;
        if now == state.last[seat] {
            continue;
        }
        state.last[seat] = now;
        match buttons {
            PRESS => {
                state.presses[seat] += 1;
                state.changed |= 1 << seat;
            }
            GO => {
                state.newcomer = command.actor.0 as u64;
                state.depart = arg as u64 + 1;
            }
            RELAY => state.relay = arg as u64,
            TALLY => state.tally = state.identities[seat],
            SETTLE => {
                let identity = state.identities[seat];
                if !state.settled.contains(&identity)
                    && let Some(slot) = state.settled.iter_mut().find(|s| **s == 0)
                {
                    *slot = identity;
                }
            }
            FIGHT if state.fighting == 0 => {
                (state.fighting, state.fights, state.fight_started) = (1, state.fights + 1, world_tick);
                (state.fighter, state.fighter_identity) = (command.actor.0 as u64 + 1, state.identities[seat]);
            }
            PEACE => state.fighting = 0,
            _ => {}
        }
    }
    if state.present > 0 {
        state.counter += 1;
    }
}

fn state(world: &World) -> State {
    *world.resource::<State>()
}

impl Game for Toy {
    type Command = Press;
    const NAME: &'static str = "toy";
    const TICK_HZ: u32 = 10;

    fn schema() -> Schema {
        Schema::builder().component::<State>(View::Always).build()
    }
    fn schedule() -> Schedule<Press> {
        Schedule::new().add("rules", rules)
    }
    fn init(world: &mut World, _: u64) {
        world.insert_resource(State::default());
    }
    fn levels() -> Vec<&'static str> {
        vec![LEVEL, SQUARE]
    }
    fn init_level(world: &mut World, level: &str, _: u64) -> Result<(), String> {
        if !Self::levels().contains(&level) {
            return Err(format!("no level `{level}`"));
        }
        world.insert_resource(State::default());
        Ok(())
    }
    /// Every seated player, with the press it last made.
    fn last_commands(world: &World) -> Vec<ActorCommand<Press>> {
        let state = state(world);
        (0..SEATS)
            .filter(|&seat| state.actors[seat] != 0)
            .map(|seat| ActorCommand {
                actor: ActorId(state.actors[seat] as u32 - 1),
                command: Press { buttons: (state.last[seat] >> 32) as u32, arg: state.last[seat] as u32 },
            })
            .collect()
    }
    fn bot(_: ActorId, _: u64) -> Box<dyn Bot<Press>> {
        Box::new(Idle)
    }
}

impl Hosting for Toy {
    fn partitions() -> Vec<&'static str> {
        vec![SQUARE]
    }
    fn admission(world: &World, identity: u64) -> Admission {
        if Self::homes(world).contains(&identity) { Admission::Home } else { Admission::Open { vacancies: 8 } }
    }
    fn homes(world: &World) -> Vec<u64> {
        let state = state(world);
        let mut homes: Vec<u64> = std::iter::once(state.home).chain(state.settled).filter(|&i| i != 0).collect();
        homes.sort_unstable();
        homes.dedup();
        homes
    }
    fn departures(world: &World) -> Vec<Departure> {
        let state = state(world);
        if state.depart == 0 {
            return Vec::new();
        }
        vec![Departure { actor: ActorId(state.newcomer as u32), to: instance_name(state.depart - 1), arrival: ARRIVAL }]
    }
    fn instance(name: &str) -> Option<Instance> {
        let (kind, n) = name.split_once('-')?;
        let n: u64 = n.parse().ok()?;
        match kind {
            "battle" if n < 100 => Some(Instance { level: LEVEL.into(), seed: n, keep: false }),
            "kept" if n >= 100 => Some(Instance { level: LEVEL.into(), seed: n, keep: true }),
            _ => None,
        }
    }
    fn soon(world: &World) -> Vec<String> {
        state(world).soon.iter().filter(|&&n| n != 0).map(|&n| instance_name(n - 1)).collect()
    }
    fn messages(world: &World) -> Vec<Message> {
        match state(world).relay {
            0 => Vec::new(),
            n => vec![Message { to: SINK.into(), body: format!("heard {n}").into_bytes() }],
        }
    }
    fn records(world: &World) -> Vec<(u64, Record)> {
        let state = state(world);
        let tally = (state.tally != 0 && state.present > 0)
            .then(|| (state.tally, Record(state.counter.to_le_bytes().to_vec())));
        (0..SEATS)
            .filter(|seat| state.changed & 1 << seat != 0)
            .map(|seat| (state.identities[seat], Record(state.presses[seat].to_le_bytes().to_vec())))
            .chain(tally)
            .collect()
    }
    fn listing(world: &World) -> Value {
        json!({ "mark": state(world).mark })
    }
    fn founded_places() -> bool {
        true
    }
    /// A place named as asked, unless one is.
    fn charter(request: &str, places: &[Listed<'_>]) -> Result<Charter, String> {
        if places.iter().any(|p| p.name == request) {
            return Err(format!("there is a `{request}` already"));
        }
        Ok(Charter { partition: request.into(), level: LEVEL.into(), seed: 0, listing: json!({ "mark": 0 }) })
    }
    /// The founder's home.
    fn found(world: &mut World, _: &str, identity: u64, _: &str, _: &str) -> Result<(), String> {
        world.resource_mut::<State>().home = identity;
        Ok(())
    }
}

impl Observed for Toy {
    fn episodes(world: &World) -> Vec<Episode> {
        let state = state(world);
        if state.fighting == 0 {
            return Vec::new();
        }
        let participants = (state.fighter != 0)
            .then(|| Participant {
                actor: ActorId(state.fighter as u32 - 1),
                identity: state.fighter_identity,
                name: format!("#{}", state.fighter_identity),
                side: 0,
            })
            .into_iter()
            .collect();
        vec![Episode {
            id: state.fights.max(1),
            started: state.fight_started,
            last: world.tick(),
            participants,
            keep: true,
            notable: false,
            about: String::new(),
        }]
    }
    fn watching() -> Watching {
        WATCHING
    }
}

impl Toolkit for Toy {
    fn summary(world: &World) -> Value {
        let state = state(world);
        json!({
            "mark": state.mark,
            "home": state.home,
            "heard": state.heard,
            "arrival": state.arrival,
            "counter": state.counter,
            "tally": state.tally,
        })
    }
}
