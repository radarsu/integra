//! # integra-toy
//!
//! The smallest complete integra game, and the one the engine's own tests play: a world of one
//! resource ([`State`]) and one system, with every trait a driver asks of a game implemented as
//! simply as it can be. Read it to see what a game gives the engine; play it to test a mechanism
//! without a real game's weight.
//!
//! - **[`Game`]**: players seated as they join, their commands ([`Press`]: buttons as bits, each an
//!   action, with an argument) acting once, when one differs from the player's last;
//!   [`Game::coalesce`] keeps every press of a command dropped unapplied, and [`Game::stalled`]
//!   lets go of every button. What they ask once is a [`Gift`]: presses given away, refused when
//!   they have too few or give to nobody. Its bots ([`Wander`]) press nothing, but every command, theirs too,
//!   stirs the world ([`State::stir`]), so a replay that loses one shows.
//!   It says why it seats a player or none, and whether a command acts or is let go by
//!   (`World::note`, on the world entity: `seat`, `press`).
//! - **[`Hosting`]**: its own partition is [`SQUARE`]; its places are founded by players, named
//!   as they ask, and home to their founder and to whoever settles there ([`SETTLE`]); its
//!   instances ([`instance_name`]) are battles, and kept places from 100 on, all built from
//!   [`LEVEL`]; it sends players there ([`GO`], `go N`), says where they go soon (`soon N`,
//!   `later`), sends mail to [`SINK`] ([`RELAY`], `relay N`), keeps each player's count of presses
//!   as their record (eight bytes, little-endian: [`Hosting::check_record`] takes no other), and
//!   credits the count of ticks anyone is in it to one character ([`TALLY`], `tally N`). A look
//!   ([`Hosting::check_profile`]) is one of [`COLOURS`] colours; a provisional newcomer is a
//!   guest in one of them.
//! - **[`Observed`]**: an episode at a word (`fight`, `peace`) or a player's ([`FIGHT`],
//!   [`PEACE`]: the player its one participant), kept to replay, watched as [`WATCHING`] says.
//! - **[`Toolkit`]**: its world summed up as JSON.
//!
//! A test drives it by its players' commands, or by messages it sends straight into a partition
//! (each a word and a number, as above; `mark N`, `home N` and `away` besides). Its data is
//! [`ROOT`]: what a server reads with `--data` and a client names by its fingerprint; its rules
//! read none of it.

use bytemuck::{Pod, Zeroable};
use integra_kernel::{
    ActorCommand, ActorId, Admission, Ask, Bot, Charter, Departure, EntityId, Episode, Event, Game, Hosting, Instance,
    Listed, Message, Observed, Participant, Profile, Record, Rules, Schedule, Schema, TickInput, Toolkit, View,
    Watching, World,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The toy's data directory: a `pack.json` and one file.
pub const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data");

/// A player's command: `buttons`, a bit each, are actions; `arg` says to what. [`PRESS`]: its
/// record counts one more. [`GO`]: it goes to instance `arg`. [`RELAY`]: its partition tells
/// [`SINK`] `arg`. [`TALLY`]: its partition's count of ticks is credited to it from now on,
/// whether it stays or not. [`SETTLE`]: its partition calls it home from now on, beside its
/// founder. [`FIGHT`] and [`PEACE`]: it starts a fight it takes part in, and ends it. A command
/// acts once, when it differs from the player's last (the server repeats a late one).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
pub struct Press {
    pub buttons: u32,
    pub arg: u32,
}

pub const PRESS: u32 = 1;
pub const GO: u32 = 1 << 1;
pub const RELAY: u32 = 1 << 2;
pub const TALLY: u32 = 1 << 3;
pub const FIGHT: u32 = 1 << 4;
pub const PEACE: u32 = 1 << 5;
pub const SETTLE: u32 = 1 << 6;

/// How episodes are screened: how many ticks behind a live watcher sees, and how many a replay
/// shows before and after.
pub const WATCHING: Watching = Watching { delay: 5, lead: 2, tail: 5 };
/// What a player sent through a [`GO`] hands over to where it arrives.
pub const ARRIVAL: u64 = 7;
/// The players the toy keeps a record for at once.
const SEATS: usize = 4;
/// How many colours a look may be (a [`Profile`]'s first byte, 1 to this; every other byte 0).
pub const COLOURS: u8 = 8;

/// Everything the toy keeps, a resource of its world.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
pub struct State {
    /// What `mark N` set.
    pub mark: u64,
    /// The identity it calls home (`home N`, `away`, its founder), 0 for none.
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
    /// Every command applied, anyone's (a bot's too), folded in turn: what makes two worlds that
    /// were sent different commands differ.
    pub stir: u64,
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

/// The toy's bot: it presses nothing, and moves its argument on every tick, as its seed says.
pub struct Wander {
    seed: u64,
}

impl Bot<Press> for Wander {
    fn think(&mut self, world: &World, _: ActorId) -> Press {
        Press { buttons: 0, arg: mix(self.seed, world.tick()) as u32 }
    }
}

/// What a player asks once: to give `presses` of its count to the player of actor `to`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gift {
    pub to: u32,
    pub presses: u64,
}

/// Why a [`Gift`] is not given.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotGiven {
    /// No such player is seated.
    Nobody,
    /// The giver has only so many.
    TooFew { has: u64 },
}

impl Ask for Gift {
    const NAME: &'static str = "toy.Gift";
    type Refused = NotGiven;

    fn carry_out(self, world: &mut World, who: EntityId) -> Result<(), NotGiven> {
        let state = world.resource_mut::<State>();
        let from = seat_of(who);
        let to = state.actors.iter().position(|&a| a == self.to as u64 + 1).ok_or(NotGiven::Nobody)?;
        let has = state.presses[from];
        if has < self.presses {
            return Err(NotGiven::TooFew { has });
        }
        state.presses[from] -= self.presses;
        state.presses[to] += self.presses;
        state.changed |= 1 << from | 1 << to;
        Ok(())
    }
}

/// The entity standing for seat `seat` of [`State`] (the toy keeps its players in one resource), and
/// the seat it stands for: whom a player's asks are carried out for.
fn avatar(seat: usize) -> EntityId {
    EntityId(seat as u64 + 1)
}

fn seat_of(avatar: EntityId) -> usize {
    avatar.0 as usize - 1
}

fn register(rules: &mut Rules<Press>) {
    rules.component::<State>(View::Always);
    rules.askers(|world, actor| state(world).actors.iter().position(|&a| a == actor.0 as u64 + 1).map(avatar));
    rules.system("rules", self::rules);
    rules.ask::<Gift>().after("rules");
}

/// `a` and `b` mixed into one number, every bit of each telling.
fn mix(a: u64, b: u64) -> u64 {
    (a.rotate_left(17) ^ b).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

fn rules(world: &mut World, input: &TickInput<Press>) {
    let world_tick = world.tick();
    let noter = world.noter();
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
                // Why a seat is given or not: what the toy notes (`World::note`, through the
                // noter taken before its state is written).
                if *identity == 0 {
                    noter.note(EntityId::WORLD, "seat", || {
                        format!("seats nobody for actor {}: it has no identity", actor.0)
                    });
                } else if let Some(seat) = state.actors.iter().position(|&a| a == 0) {
                    state.actors[seat] = actor.0 as u64 + 1;
                    state.identities[seat] = *identity;
                    state.presses[seat] = presses(record);
                    state.last[seat] = 0;
                    noter.note(EntityId::WORLD, "seat", || {
                        format!("seats actor {} (identity {identity}) in seat {seat}", actor.0)
                    });
                } else {
                    noter.note(EntityId::WORLD, "seat", || {
                        format!("seats nobody for actor {}: all {SEATS} seats are taken", actor.0)
                    });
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
        let Press { buttons, arg } = command.command;
        let now = (buttons as u64) << 32 | arg as u64;
        state.stir = mix(state.stir, mix(command.actor.0 as u64, now));
        let Some(seat) = state.actors.iter().position(|&a| a == command.actor.0 as u64 + 1) else { continue };
        if now == state.last[seat] {
            noter.note(EntityId::WORLD, "press", || {
                format!("ignores actor {}'s command: the same as its last, which acted once", command.actor.0)
            });
            continue;
        }
        state.last[seat] = now;
        noter.note(EntityId::WORLD, "press", || {
            format!("acts on actor {}'s new command: buttons {buttons:#b}, arg {arg}", command.actor.0)
        });
        if buttons & PRESS != 0 {
            state.presses[seat] += 1;
            state.changed |= 1 << seat;
        }
        if buttons & GO != 0 {
            state.newcomer = command.actor.0 as u64;
            state.depart = arg as u64 + 1;
        }
        if buttons & RELAY != 0 {
            state.relay = arg as u64;
        }
        if buttons & TALLY != 0 {
            state.tally = state.identities[seat];
        }
        if buttons & SETTLE != 0 {
            let identity = state.identities[seat];
            if !state.settled.contains(&identity)
                && let Some(slot) = state.settled.iter_mut().find(|s| **s == 0)
            {
                *slot = identity;
            }
        }
        if buttons & FIGHT != 0 && state.fighting == 0 {
            (state.fighting, state.fights, state.fight_started) = (1, state.fights + 1, world_tick);
            (state.fighter, state.fighter_identity) = (command.actor.0 as u64 + 1, state.identities[seat]);
        }
        if buttons & PEACE != 0 {
            state.fighting = 0;
        }
    }
    if state.present > 0 {
        state.counter += 1;
    }
}

/// The presses a record holds: none in an empty one.
fn presses(record: &Record) -> u64 {
    record.0.as_slice().try_into().map_or(0, u64::from_le_bytes)
}

fn state(world: &World) -> State {
    *world.resource::<State>()
}

impl Game for Toy {
    type Command = Press;
    const NAME: &'static str = "toy";
    const TICK_HZ: u32 = 10;

    fn schema() -> Schema {
        Rules::of(&[register]).schema()
    }
    fn schedule() -> Schedule<Press> {
        Rules::of(&[register]).schedule()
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
    /// Every seated player, with the command it last had applied.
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
    fn actor_entity(world: &World, actor: ActorId) -> Option<EntityId> {
        state(world).actors.iter().position(|&a| a == actor.0 as u64 + 1).map(avatar)
    }
    /// Cut off, a player lets go of every button.
    fn stalled(command: Press) -> Press {
        Press { buttons: 0, ..command }
    }
    /// The buttons of both, with the argument of the one kept.
    fn coalesce(dropped: Press, kept: Press) -> Press {
        Press { buttons: dropped.buttons | kept.buttons, ..kept }
    }
    fn bot(_: ActorId, seed: u64) -> Box<dyn Bot<Press>> {
        Box::new(Wander { seed })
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
    /// A count, eight bytes little-endian, or nothing yet.
    fn check_record(record: &Record) -> Result<(), String> {
        match record.0.len() {
            0 | 8 => Ok(()),
            n => Err(format!("a toy record is a count of 8 bytes, not {n}")),
        }
    }
    /// One of the [`COLOURS`], and nothing else.
    fn check_profile(profile: &Profile) -> Result<(), String> {
        match profile.0 {
            [colour, ref rest @ ..] if (1..=COLOURS).contains(&colour) && rest.iter().all(|&b| b == 0) => Ok(()),
            _ => Err(format!("a toy look is one of {COLOURS} colours and nothing else")),
        }
    }
    fn example_profile() -> Profile {
        colour(1)
    }
    /// A guest, numbered and coloured by the seed.
    fn newcomer(seed: u64) -> Option<(String, Profile)> {
        Some((format!("Guest{}", seed % 100_000), colour(1 + (seed % COLOURS as u64) as u8)))
    }
    fn listing(world: &World) -> Value {
        json!({ "mark": state(world).mark })
    }
    fn founded_places() -> bool {
        true
    }
    /// A place called as asked, unless one hosted or being founded is called so, whatever the
    /// case. Its partition is its name; where a world kept but not hosted has that name, its name
    /// with the first number after it that none has.
    fn charter(request: &str, places: &[Listed<'_>]) -> Result<Charter, String> {
        if places.iter().any(|p| !p.listing.is_null() && p.name.eq_ignore_ascii_case(request)) {
            return Err(format!("there is a place called {request} already"));
        }
        let taken = |name: &str| places.iter().any(|p| p.name.eq_ignore_ascii_case(name));
        let partition = std::iter::once(request.to_string())
            .chain((2..).map(|n| format!("{request}-{n}")))
            .find(|name| !taken(name))
            .expect("a free number");
        Ok(Charter { partition, level: LEVEL.into(), seed: 0, listing: json!({ "mark": 0 }) })
    }
    /// The founder's home.
    fn found(world: &mut World, _: &str, identity: u64, _: &str, _: &str) -> Result<(), String> {
        world.resource_mut::<State>().home = identity;
        Ok(())
    }
    fn example_charter() -> Option<String> {
        Some("plaza".into())
    }
    /// `spare-N`, the first such name no place has.
    fn spare_charter(places: &[Listed<'_>]) -> Option<String> {
        (1..).map(|n| format!("spare-{n}")).find(|name| !places.iter().any(|p| p.name.eq_ignore_ascii_case(name)))
    }
}

/// A look of colour `n`.
fn colour(n: u8) -> Profile {
    let mut profile = Profile::NONE;
    profile.0[0] = n;
    profile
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
