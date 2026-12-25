//! **Hosting**: the places a driver hosting many partitions (a server) keeps, and how actors live
//! in and move between them. [`Hosting`] is what such a driver asks of a [`Game`] besides its
//! simulation: which partitions it hosts and how a signing-in identity is routed to one
//! ([`Hosting::partitions`], [`Hosting::admission`]), how actors and messages travel between them
//! ([`Hosting::departures`], [`Hosting::instance`], [`Hosting::transit`], [`Hosting::messages`]),
//! what is kept of an identity ([`Hosting::records`], its [`Profile`] checked by
//! [`Hosting::check_profile`] and changed in play by [`Hosting::profiles`]; a provisional
//! newcomer's made up by [`Hosting::newcomer`]), how a stored world comes back ([`Hosting::restored`]) and what
//! anyone may see of a place before signing in ([`Hosting::listing`]); and, where the game's
//! places are founded by players (a town, a guild hall), how a newcomer's request becomes a new
//! persistent partition kept like the game's own ([`Hosting::founded_places`],
//! [`Hosting::charter`], [`Hosting::found`]; one the driver founds itself for a newcomer it
//! seats when every place is full, [`Hosting::spare_charter`]).
//!
//! None of these run inside the simulation; each is a pure function of a world, or of nothing.
//! Every method has a default: a game that is one world implements `Hosting` empty. Three of them
//! are by default what the game's features wrote or registered, so a game made of features gathers
//! none of them by hand: who leaves is who the rules sent away ([`World::depart`],
//! [`crate::departing`]), an instance is built by the feature whose name it is
//! ([`Rules::instance`](crate::Rules::instance)), and a restored world is what every feature's
//! cleanup leaves of it ([`Rules::restored`](crate::Rules::restored)).

use std::any::TypeId;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::component::Schema;
use crate::game::Game;
use crate::id::ActorId;
use crate::input::{Profile, Record};
use crate::world::World;
use serde::Serialize;

/// What a driver hosting the game's places (a server) asks of it, besides its simulation:
/// see the [module docs](self).
pub trait Hosting: Game {
    /// The levels a server hosts together when not told otherwise, as one persistent partition
    /// each, named after its level (places players live in and move between). The default: none,
    /// so a server hosts the single world [`Game::init`] builds.
    fn partitions() -> Vec<&'static str> {
        Vec::new()
    }

    /// How a partition's world regards an identity (see [`Event::Join`](crate::Event)): as one of
    /// its own, as someone it would take in, or not at all. A driver with several partitions sends
    /// a signing-in identity to the one that calls it [`Admission::Home`], else to an
    /// [`Admission::Open`] one, which the game then admits on its fresh join. An instance
    /// ([`Hosting::instance`]) that calls an identity [`Admission::Home`] comes before anywhere
    /// else (a match it still holds a place in when its connection dropped: it signs back into
    /// it); an instance takes nobody else at sign-in. A driver that keeps characters never makes
    /// two of one account's at home in the same partition: it takes a character in only where
    /// none of its account's others is [`Admission::Home`]. The default: open to everyone, without
    /// limit.
    fn admission(_world: &World, _identity: u64) -> Admission {
        Admission::Open { vacancies: u32::MAX }
    }

    /// Every identity this world calls one of its own ([`Admission::Home`]), ascending: what a
    /// driver that cannot ask every world at sign-in (partitions spread over several machines)
    /// keeps an index of, to send a signing-in identity home. Must agree with
    /// [`Hosting::admission`]: `admission(world, i) == Home` exactly for the identities listed.
    /// The default: none.
    fn homes(_world: &World) -> Vec<u64> {
        Vec::new()
    }

    /// The actors the last tick sent to another partition (through a gate, a portal, a
    /// transition), each with where to and what to hand over on arrival. A driver reads this after
    /// every tick: it ends each actor's seat here and joins it there, with `arrival` in its join.
    /// Rules must not rely on it happening: a destination the driver does not host leaves the
    /// actor where it is. The default: every actor the rules sent away in that tick
    /// ([`World::depart`], [`crate::departing`]), by entity; nobody in a game that never does.
    fn departures(world: &World) -> Vec<Departure> {
        crate::departing::departures(world)
    }

    /// An **instance**: a partition the game builds on demand, the first time the rules send an
    /// actor to a name nobody hosts ([`Hosting::departures`]): a mission's map, a course, a dungeon,
    /// from one of its levels and a seed. A driver builds it off its simulation thread and keeps
    /// the actor where it is until it is ready, then moves it there, with its arrival. An
    /// instance is not listed, and nobody is routed there at sign-in but those it calls its own
    /// ([`Hosting::admission`]); once hosted, later departures go straight there. Once nobody is
    /// in it and it calls nobody its own ([`Hosting::homes`]) a driver may let it go: saved first
    /// if it is [`Instance::keep`], and hosted again from that the next time, else gone.
    /// Must depend on nothing but its argument.
    /// The default: what the first of the game's features that builds instances by that name
    /// says ([`Rules::instance`](crate::Rules::instance), in registration order); `None`, a name
    /// the game builds nothing for (the actor stays), where none does.
    fn instance(name: &str) -> Option<Instance> {
        schema_of::<Self>().instance(name)
    }

    /// The instances ([`Hosting::instance`]) the actors in this world are likely to be sent to
    /// shortly (a player walking up to a gate whose way out leads there), each named once: a hint,
    /// so a driver can start building one ahead and the departure that follows finds it hosted,
    /// instead of making the actor wait for its build. A driver asks this now and then (about once
    /// a second) of every partition that stepped, so it should cost little; it builds at most a
    /// few at once, skips those hosted or being built, and lets one nobody arrives in go as it
    /// lets any vacant instance go. Rules must not rely on it: a name the driver does not build
    /// changes nothing, and a departure there builds it as always. The default: none.
    fn soon(_world: &World) -> Vec<String> {
        Vec::new()
    }

    /// What an operator moving `actor` out of `world` to another partition (a server's `visit`
    /// tool, not the rules) hands over on arrival: a [`Departure::arrival`] code, so the
    /// destination treats it as a traveller rather than a newcomer. 0 for a fresh join, the
    /// default.
    fn transit(_world: &World, _actor: ActorId) -> u64 {
        0
    }

    /// What the last tick sent to other partitions: each [`Message`] to a partition by name,
    /// with a body only the game reads. A driver hosting several reads this after every tick
    /// (after [`Hosting::records`]) and delivers each as an [`Event::Message`](crate::Event) in its
    /// destination's next tick: senders in hosted order, each sender's in the order listed here.
    /// A partition may send to itself. Rules must not rely on delivery: a message to a partition
    /// the driver does not host, one longer than [`Message::MAX_LEN`], or one past
    /// [`Message::MAX_PER_TICK`] is dropped, and a driver hosting one partition never asks. The
    /// default: the letters that go from the world's outbox ([`crate::mail`]), never more than
    /// that many (none in a game that registers no letter).
    fn messages(world: &World) -> Vec<Message> {
        crate::mail::messages(world)
    }

    /// The identities whose [`Record`] the last tick changed, each with its record as it is now
    /// (at most [`Record::MAX_LEN`] bytes): what a driver that keeps identities (a server's
    /// characters) stores for them and hands over in every later [`Event::Join`](crate::Event) of
    /// that identity, in this partition or any other. A driver reads this after every tick,
    /// before it carries out [`Hosting::departures`], so an actor that moves arrives with what it
    /// earned on the way out. Identity 0 (nobody in particular) is never kept. Rules must not rely
    /// on a record being kept: a driver without identities ignores them. The default: none.
    fn records(_world: &World) -> Vec<(u64, Record)> {
        Vec::new()
    }

    /// A world loaded from storage with this build's schema: clean up transient session state
    /// before it is stepped, refusing incompatible content. `level` is the level the partition
    /// was created from, if any. Nobody is connected
    /// to a restored world: actors still in it are gone. Must depend on nothing but its arguments.
    /// Returns what was done, for an operator's log. The default: what each of the game's
    /// features does to such a world ([`Rules::restored`](crate::Rules::restored), [`restore`]);
    /// nothing in a game none of whose features does anything.
    fn restored(world: &mut World, level: Option<&str>) -> Result<serde_json::Value, String> {
        restore(world, level)
    }

    /// What anyone may know of a partition before signing in (its name, how full it is), shown by
    /// a driver's public listing. Must reveal nothing hidden. The default shows nothing.
    fn listing(_world: &World) -> serde_json::Value {
        serde_json::Value::Null
    }

    /// Whether a character (an identity a driver keeps: one of an account's) is made with a
    /// [`Profile`] its player picks: a driver that keeps characters then asks a player with none
    /// to make one first. Without, it makes an account's first character itself, named after the
    /// account and with no profile. The default: no.
    fn profile_required() -> bool {
        false
    }

    /// Why `profile` is not one this game accepts, if it is not: what a driver checks before it
    /// keeps a profile for an identity. Rules must still cope with any profile in a join (a
    /// recording, a tool). Must depend on nothing but its argument (and the game's
    /// data). The default accepts any.
    fn check_profile(_profile: &Profile) -> Result<(), String> {
        Ok(())
    }

    /// Validate a saved record before joining. Unsupported records are errors, not fresh
    /// characters. The default accepts any record; the game owns its format.
    fn check_record(_record: &Record) -> Result<(), String> {
        Ok(())
    }

    /// A profile [`Hosting::check_profile`] accepts, for tools that make identities up (load tests).
    /// The default: none.
    fn example_profile() -> Profile {
        Profile::NONE
    }

    /// The character a driver makes up for a **provisional** account (one a newcomer plays at
    /// once, with no form to fill: `integra_protocol::Auth::Provisional`): its name (as
    /// `integra_protocol::check_name` allows) and a profile [`Hosting::check_profile`] accepts,
    /// from `seed`. A driver tries other seeds while the name is taken, so different seeds should
    /// mostly give different names. Must depend on nothing but its argument (and the game's
    /// data). The default: `None`, a game that takes no provisional accounts.
    fn newcomer(_seed: u64) -> Option<(String, Profile)> {
        None
    }

    /// The identities whose [`Profile`] the last tick changed (a look changed at a mirror), each
    /// with its profile as it is now (one [`Hosting::check_profile`] accepts): what a driver that
    /// keeps identities stores for them and hands over in every later join, as it does
    /// [`Hosting::records`]. Rules must not rely on it being kept. The default: none.
    fn profiles(_world: &World) -> Vec<(u64, Profile)> {
        Vec::new()
    }

    /// Whether the places players live in are founded by players: a newcomer who belongs nowhere
    /// chooses one to live in, or founds a new one ([`Hosting::charter`]), before playing, instead
    /// of being seated wherever there is room. The default: no.
    fn founded_places() -> bool {
        false
    }

    /// The partition a founding request asks for: `request` is text only the game reads (what a
    /// client sent to found a place), `places` every place hosted or being founded now (each one's
    /// name and listing, [`Hosting::listing`]; a place being founded lists as its charter says), and
    /// every name taken by a world kept but not hosted (listed as `null`).
    /// Returns what to build (the partition's name, at most 32 bytes, the level and seed it is
    /// built from, and what it lists as until it is hosted), or why it cannot be founded, for
    /// people. Must depend on nothing but its arguments. The default founds nothing.
    fn charter(_request: &str, _places: &[Listed<'_>]) -> Result<Charter, String> {
        Err(format!("`{}` has no places to found", Self::NAME))
    }

    /// Make a world just built for a [`Charter`] (from its level and seed) what was asked for,
    /// and its founder's: `partition` is the charter's (the place it becomes), `request` the one
    /// the charter was made from, `identity` (as in [`Event::Join`](crate::Event)) and `founder`
    /// the founder, and the name people know them by. Runs once, on the world's tick 0, before it
    /// is recorded or hosted, so it is part of the world's first state. Must depend on nothing but
    /// its arguments. The default changes nothing.
    fn found(
        _world: &mut World,
        _partition: &str,
        _identity: u64,
        _founder: &str,
        _request: &str,
    ) -> Result<(), String> {
        Ok(())
    }

    /// A founding request [`Hosting::charter`] accepts in a realm with no places yet, for tools that
    /// make identities up (load tests). The default: none.
    fn example_charter() -> Option<String> {
        None
    }

    /// A founding request for a place the driver founds by itself: for a newcomer it seats where
    /// it sees fit (a provisional account's character) when no place has room. `places` are as
    /// [`Hosting::charter`] is shown them, so the request can pick a name none of them has (and
    /// whatever else suits the realm as it is); it is then chartered as any other. Must depend on
    /// nothing but its argument. The default: none, so such a newcomer is asked to choose.
    fn spare_charter(_places: &[Listed<'_>]) -> Option<String> {
        None
    }

    /// **Live data**: the directories (relative to the game's data root, `/` between names) whose
    /// `.json` files a driver watching that root (a server's `--live-data`) hands the game
    /// whenever one changes, so a running world follows its data files without a restart. The
    /// driver uses tool [`LIVE_DATA_TOOL`] in every partition it hosts, with `files`: a JSON
    /// object, as text, of every `.json` file directly in each directory that changed (by its
    /// path relative to the root), and `level`: the partition's level, if it was built from one.
    /// The tool is an op like any other (recorded, replayed), so the game must offer it, and
    /// whatever it does with the files follows from them alone. The default: none.
    fn live_data() -> Vec<&'static str> {
        Vec::new()
    }
}

/// The tool a driver watching the game's data uses when [`Hosting::live_data`] changes.
pub const LIVE_DATA_TOOL: &str = "reload_data";

/// What one feature does to a world loaded from storage, before it is stepped
/// ([`Rules::restored`](crate::Rules::restored)): with the level the partition was created from,
/// if any, what it did (null: nothing worth telling), or why the world is refused.
pub type Restore = fn(&mut World, Option<&str>) -> Result<serde_json::Value, String>;

/// How one feature builds the instances named its way ([`Rules::instance`](crate::Rules::instance)):
/// what to build for a name of its own, `None` for any other.
pub type BuildInstance = fn(&str) -> Option<Instance>;

/// Game `G`'s schema ([`Game::schema`], a pure function of the game's build), built once per
/// process: what a default with no world to read it from asks ([`Hosting::instance`]), which a
/// driver asks with no world at hand (a control plane, a prewarmer) on every departure it carries
/// out, where building the schema afresh would cost a millisecond each time.
fn schema_of<G: Game + ?Sized>() -> Arc<Schema> {
    static BUILT: OnceLock<Mutex<Vec<(TypeId, Arc<Schema>)>>> = OnceLock::new();
    let mut built = BUILT.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner);
    let game = TypeId::of::<G>();
    if let Some((_, schema)) = built.iter().find(|(id, _)| *id == game) {
        return Arc::clone(schema);
    }
    let schema = Arc::new(G::schema());
    built.push((game, Arc::clone(&schema)));
    schema
}

/// What each feature registered does to `world`, loaded from storage ([`Rules::restored`](crate::Rules::restored)),
/// in registration order: what [`Hosting::restored`] is unless a game says otherwise. The first
/// that refuses the world stops it with its reason. What they did, each that said something by
/// its name; null if none did.
pub fn restore(world: &mut World, level: Option<&str>) -> Result<serde_json::Value, String> {
    let schema = Arc::clone(world.schema());
    let mut report = serde_json::Map::new();
    for &(name, run) in schema.restores() {
        let done = run(world, level)?;
        if !done.is_null() {
            report.insert(name.to_string(), done);
        }
    }
    Ok(if report.is_empty() { serde_json::Value::Null } else { serde_json::Value::Object(report) })
}

/// A **lease epoch**: a driver that hosts partitions on several machines (a fleet's control plane)
/// gives a machine the right to host a partition, and to write what is stored of it, under an
/// epoch one higher every time the partition is given to a machine (hosted the first time, after a
/// machine is lost, moved to another). Only the holder of the newest epoch writes: one that lost a
/// partition and does not know it yet writes under an older epoch, which nothing reads (a store
/// keeps every epoch apart). The same numbers count a driver's claims of an identity to play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, serde::Deserialize)]
pub struct Epoch(pub u64);

/// How a partition regards an identity ([`Hosting::admission`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Admission {
    /// It belongs here.
    Home,
    /// It does not belong here yet, and this partition would take it in: room for `vacancies`
    /// more.
    Open { vacancies: u32 },
    /// It does not belong here, and no newcomer is taken in.
    Closed,
}

/// An actor the rules sent to another partition ([`Hosting::departures`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Departure {
    pub actor: ActorId,
    /// The partition it goes to, by name.
    pub to: String,
    /// Handed to the destination in the actor's [`Event::Join`](crate::Event): what the game
    /// wants to know there (where it came from, say). Never 0.
    pub arrival: u64,
}

/// What an instance is built from ([`Hosting::instance`]): one of the game's levels
/// ([`Game::levels`]) and the seed, and whether it is kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Instance {
    pub level: String,
    pub seed: u64,
    /// A place whose world outlives a visit (a territory with what was captured in it): a driver
    /// saves it when nobody is left in it and it is let go, and hosts it again from what it saved
    /// the next time the rules send someone there, instead of building it afresh. A world not
    /// kept (a battle) is built anew every time.
    pub keep: bool,
}

/// A place as [`Hosting::charter`] is shown it: hosted, being founded, or only a name taken (a world
/// the server keeps but does not host, listed as `null`).
#[derive(Clone, Copy, Debug)]
pub struct Listed<'a> {
    /// The partition's name.
    pub name: &'a str,
    /// What it lists as ([`Hosting::listing`], or a place being founded: its [`Charter::listing`]).
    pub listing: &'a serde_json::Value,
}

/// What a founding request makes ([`Hosting::charter`]): a new persistent partition.
#[derive(Clone, Debug, PartialEq)]
pub struct Charter {
    /// The partition's name: unique, at most 32 bytes.
    pub partition: String,
    /// The level it is built from ([`Game::levels`]), and the seed.
    pub level: String,
    pub seed: u64,
    /// What it lists as while it is being founded (for the next request's `places`).
    pub listing: serde_json::Value,
}

/// Data the rules sent to another partition ([`Hosting::messages`]), which reaches it as an
/// [`Event::Message`](crate::Event) naming the sender.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Message {
    /// The partition it goes to, by name.
    pub to: String,
    /// What it says: opaque to everything but the game, at most [`Message::MAX_LEN`] bytes.
    #[serde(with = "crate::bytes")]
    pub body: Vec<u8>,
}

impl Message {
    /// The most bytes a body holds: a driver drops a longer one.
    pub const MAX_LEN: usize = 4096;
    /// The most messages one partition's tick sends ([`Hosting::messages`]): a driver delivers
    /// no more, so no place floods the others' inputs, and the outbox ([`crate::mail`]) paces its
    /// letters under it.
    pub const MAX_PER_TICK: usize = 64;
}
