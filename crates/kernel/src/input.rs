use serde::{Deserialize, Serialize};

use crate::ask::ActorAsk;
use crate::id::ActorId;
use crate::tool::Op;

/// Everything that enters a partition from outside during one tick.
///
/// This is the whole interface between a simulation and the world beyond it. A network server,
/// an input log, a bot and an AI agent all produce the same thing, and the sequence of
/// `TickInput`s *is* the recording: replaying it from a snapshot reproduces the run exactly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TickInput<C> {
    /// The tick this input is for; must equal the world's tick when applied.
    pub tick: u64,
    /// What happened besides actors' commands (joins, leaves, what they said, what other
    /// partitions sent, the time), applied in this order.
    pub events: Vec<Event>,
    /// Operator tools used this tick ([`Op`]), applied in this order to the world as it stands at
    /// the start of the tick, before any system runs.
    pub ops: Vec<Op>,
    /// At most one command per actor, sorted by actor.
    pub commands: Vec<ActorCommand<C>>,
    /// What actors asked once ([`crate::ask`]), each in this one tick of all: sorted by actor, each
    /// actor's in the order asked.
    pub asks: Vec<ActorAsk>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// An actor starts feeding commands; the game decides what it controls.
    ///
    /// `identity` is who the driver vouches the actor is (one of an account's characters, say),
    /// so a game can keep what belongs to someone across sessions; 0 is nobody in particular
    /// (bots, tools, tests). `name` is that identity as people know them (a character's name),
    /// for the game to show others; empty for nobody in particular.
    /// `arrival` is what the game itself handed over when the actor left another partition for
    /// this one ([`Departure::arrival`](crate::Departure)); 0 for a fresh connection.
    /// `profile` is what the driver keeps for that identity on the game's behalf (a character):
    /// the same in every join of it, [`Profile::NONE`] if it has none. `record` is what the rules
    /// last earned for that identity ([`Record`], reported by
    /// [`Hosting::records`](crate::Hosting::records)): its progress as it stood when it left the last
    /// partition it was in, [`Record::NONE`] if it has none yet. `origin` is where on Earth the
    /// driver says the actor plays from ([`Origin`]: the region it connects through),
    /// [`Origin::UNKNOWN`] for nobody in particular or a driver that cannot tell. `provisional`:
    /// the identity's account is provisional (made on the spot, signed in by a token alone until
    /// its player secures it with a name and a password, deleted if left unplayed for long), so
    /// what it has may vanish; a game may hold back what such an account should not do (give
    /// what it has away, rank). The next join after it is secured says `false`, with the name it
    /// goes by then.
    Join {
        actor: ActorId,
        identity: u64,
        name: String,
        arrival: u64,
        profile: Profile,
        record: Record,
        origin: Origin,
        provisional: bool,
    },
    /// An actor stops; the game decides what happens to what it controlled.
    Leave(ActorId),
    /// An actor says something (chat): the game decides who hears it, and how much of it to keep.
    ///
    /// `name` is who the driver vouches is speaking, as people know them (a character's name;
    /// empty for nobody in particular), and `text` is what was said, as the driver received it
    /// (bounded by the driver, not checked here). Words are input like any other: they are in
    /// the recording, they replay, and the game can make them world state that views hide.
    Say { actor: ActorId, name: String, text: String },
    /// What another partition's rules sent this one ([`Hosting::messages`](crate::Hosting::messages)).
    ///
    /// `from` is the sending partition's name as the driver hosts it: the game trusts it, since a
    /// body never says who sent it. `body` is opaque to everything but the game (at most
    /// [`Message::MAX_LEN`](crate::Message::MAX_LEN) bytes). A message is delivered in the
    /// destination's next tick, and is recorded and replayed like any other input.
    Message {
        from: String,
        #[serde(with = "crate::bytes")]
        body: Vec<u8>,
    },
    /// What time the driver says it is: `unix` is whole seconds since the Unix epoch, UTC.
    ///
    /// A driver with a clock (a server) sends it on every partition's first tick and then once a
    /// minute, so rules can follow the calendar (a turn of the day) without reading a clock;
    /// it is recorded like any other input, so a replay sees the same times. A driver without one
    /// (tests, `integra sim`) never sends it: rules must work without it.
    Time { unix: u64 },
    /// `identity` (as in [`Event::Join`]) is gone for good (a character its player deleted): what
    /// the world keeps for it may go, and it will never join again. A driver sends it to every
    /// partition it keeps, at once, never while the identity is in play anywhere.
    Forget { identity: u64 },
}

impl Event {
    /// An anonymous, fresh join: no identity, arriving from nowhere.
    pub const fn join(actor: ActorId) -> Event {
        Event::Join {
            actor,
            identity: 0,
            name: String::new(),
            arrival: 0,
            profile: Profile::NONE,
            record: Record::NONE,
            origin: Origin::UNKNOWN,
            provisional: false,
        }
    }
}

/// Where on Earth an actor plays from, as the driver vouches ([`Event::Join`]): the region it
/// connects through (a server fleet's region, by its number) and where that region is. Coarse on
/// purpose: rules use it to keep players who are near each other near each other (whom they meet,
/// where their places lie), never to locate a person.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Origin {
    /// The driver's number for the region (0: unknown).
    pub region: u16,
    /// Where the region is: latitude and longitude, in hundredths of a degree.
    pub latitude: i16,
    pub longitude: i16,
}

impl Origin {
    pub const UNKNOWN: Origin = Origin { region: 0, latitude: 0, longitude: 0 };

    pub fn is_unknown(&self) -> bool {
        self.region == 0
    }
}

/// What a driver keeps for an identity on the game's behalf, outside any world, and hands over in
/// every [`Event::Join`] of that identity: a character, a livery, a loadout chosen before playing.
/// Opaque to everything but the game, which says which ones it accepts
/// ([`Hosting::check_profile`](crate::Hosting::check_profile)) and whether one is required before
/// joining ([`Hosting::profile_required`](crate::Hosting::profile_required)). All zeros is none.
///
/// Serialised as 32 hex digits in human-readable formats (JSON), as bytes otherwise.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Profile(pub [u8; Profile::LEN]);

impl Profile {
    pub const LEN: usize = 16;
    pub const NONE: Profile = Profile([0; Profile::LEN]);

    pub fn is_none(&self) -> bool {
        *self == Profile::NONE
    }
}

impl std::fmt::Display for Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl std::fmt::Debug for Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Profile({self})")
    }
}

impl std::str::FromStr for Profile {
    type Err = String;

    fn from_str(text: &str) -> Result<Profile, String> {
        if text.len() != 2 * Profile::LEN || !text.is_ascii() {
            return Err(format!("a profile is {} hex digits", 2 * Profile::LEN));
        }
        let mut bytes = [0; Profile::LEN];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).map_err(|e| e.to_string())?;
        }
        Ok(Profile(bytes))
    }
}

impl Serialize for Profile {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() { s.serialize_str(&self.to_string()) } else { self.0.serialize(s) }
    }
}

impl<'de> Deserialize<'de> for Profile {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Profile, D::Error> {
        if d.is_human_readable() {
            String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
        } else {
            <[u8; Profile::LEN]>::deserialize(d).map(Profile)
        }
    }
}

/// What the rules earned for an identity and want kept beyond any one world: a character's
/// progress (experience, what it has learned), which must follow it into every partition and
/// every later session. Where a [`Profile`] is chosen once, by the player, a record is written by
/// the rules, as often as they like ([`Hosting::records`](crate::Hosting::records)), and never by a
/// client: a driver that keeps identities (a server's accounts) stores the newest one and hands
/// it over in every [`Event::Join`] of that identity, moves included, so it reaches the rules
/// deterministically (and is in the recording).
///
/// Opaque to everything but the game, which validates a record against its current format. At most [`Record::MAX_LEN`] bytes; empty is none. Serialised as hex
/// digits in human-readable formats (JSON), as bytes otherwise.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct Record(pub Vec<u8>);

impl Record {
    /// The most bytes a record holds: a driver refuses to keep a longer one.
    pub const MAX_LEN: usize = 2048;
    pub const NONE: Record = Record(Vec::new());

    pub fn is_none(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Display for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl std::fmt::Debug for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Record({self})")
    }
}

impl std::str::FromStr for Record {
    type Err = String;

    fn from_str(text: &str) -> Result<Record, String> {
        if !text.len().is_multiple_of(2) || !text.is_ascii() {
            return Err("a record is an even number of hex digits".into());
        }
        if text.len() > 2 * Record::MAX_LEN {
            return Err(format!("a record is at most {} bytes", Record::MAX_LEN));
        }
        (0..text.len() / 2)
            .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).map_err(|e| e.to_string()))
            .collect::<Result<Vec<u8>, String>>()
            .map(Record)
    }
}

impl Serialize for Record {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() { s.serialize_str(&self.to_string()) } else { crate::bytes::serialize(&self.0, s) }
    }
}

impl<'de> Deserialize<'de> for Record {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Record, D::Error> {
        if d.is_human_readable() {
            String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
        } else {
            let bytes = crate::bytes::deserialize(d)?;
            if bytes.len() > Record::MAX_LEN {
                return Err(serde::de::Error::custom(format!("a record is at most {} bytes", Record::MAX_LEN)));
            }
            Ok(Record(bytes))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActorCommand<C> {
    pub actor: ActorId,
    pub command: C,
}

impl<C> TickInput<C> {
    pub fn new(tick: u64) -> Self {
        TickInput { tick, events: Vec::new(), ops: Vec::new(), commands: Vec::new(), asks: Vec::new() }
    }

    pub fn command(&self, actor: ActorId) -> Option<&C> {
        self.commands.binary_search_by_key(&actor, |c| c.actor).ok().map(|i| &self.commands[i].command)
    }

    /// Set an actor's command, keeping the list sorted and unique.
    pub fn set_command(&mut self, actor: ActorId, command: C) {
        match self.commands.binary_search_by_key(&actor, |c| c.actor) {
            Ok(i) => self.commands[i].command = command,
            Err(i) => self.commands.insert(i, ActorCommand { actor, command }),
        }
    }
}
