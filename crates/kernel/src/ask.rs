//! **Asks**: what an actor asks of the rules once (buy this, join that party, set out for there),
//! typed, carried out exactly once, and answered.
//!
//! A command ([`Command`](crate::Command)) is what an actor does all the time: one a tick,
//! repeated while none arrives, folded together when a link stalls, guessed on for others. An ask
//! is the other kind of input, made once, and none of that may happen to it: repeated it would buy
//! twice, folded away it would be lost. So it is no field of the command. It is a value of a type of
//! its own ([`Ask`]), and the engine does for every kind what a feature would otherwise do by hand:
//!
//! - **One place says all of it.** The type is what may be asked (an enum, as rich as serde
//!   writes), [`Ask::carry_out`] what it does, [`Ask::Refused`] why it may not be done, and
//!   [`Rules::ask`](crate::Rules::ask) registers it, placed in the schedule as a system is. No bits
//!   to pack, no field to add to a command, no line in what folds, guesses or stalls one.
//! - **Exactly once, in order.** A client numbers its asks ([`Asked::serial`]) and sends each until
//!   the server says it took it; the server hands each one to one tick, in the order asked, however
//!   many messages carried it and whatever became of the commands they came with
//!   (`integra_host::Authority`, `integra_client`). The rules never see a repeat, so they keep no
//!   serials and need not be idempotent.
//! - **Input like any other.** Asks enter a world in its [`TickInput`] ([`TickInput::asks`]): they are
//!   recorded and replayed, and a client predicts its own by the same code the server runs.
//! - **Answered.** What became of one is a signal to whoever asked, and to nobody else
//!   ([`Answered`]): done, or refused and why, in the ask's own type. A client reads it as it is
//!   predicted and again as the server says it (`integra_client::Asks`), so no component keeps a
//!   last refusal for a panel to find.
//!
//! **Who asks.** An actor is a number; a rule acts for an entity. The game says once which
//! ([`Rules::askers`](crate::Rules::askers)): the entity an ask of this actor is carried out for, or
//! none while none may be (the actor has no body here, the world is held still). An ask with nobody
//! to be carried out for, or whose bytes are no ask of its kind (a client may send anything), does
//! nothing and is not answered; the client learns it was taken and came to nothing
//! (`integra_client::Outcome::Void`).

use bytemuck::{Pod, Zeroable};
use integra_math::hash::Fnv64;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::id::{ActorId, EntityId};
use crate::input::TickInput;
use crate::signal::Signal;
use crate::world::World;

mod shape;

/// The longest an ask may be on the way, in bytes: an ask names what it is about, it carries no
/// content.
pub const MAX_ASK_BYTES: usize = 128;

/// The most asks one command carries on the way ([`Sent`]): what more were made wait for the next.
pub const MAX_ASKS: usize = 2;

/// Something an actor asks of the rules once (see the [module docs](self)).
pub trait Ask: Serialize + DeserializeOwned + Send + Sync + 'static {
    /// The stable schema name, namespaced by the game (`"game.Trade"`): also the name of the system
    /// that carries it out.
    const NAME: &'static str;
    /// Bump when a value of it comes to mean something else with its shape unchanged (its variants
    /// and fields are in the schema's fingerprint already).
    const VERSION: u32 = 1;
    /// Why it may not be done. Small and plain ([`MAX_REFUSED_BYTES`]): it says which reason, and
    /// the words are whoever shows it's.
    type Refused: Copy + Serialize + DeserializeOwned + 'static;

    /// Do it for `who` ([`Rules::askers`](crate::Rules::askers)), or say why not. A refusal must
    /// leave the world as it was.
    fn carry_out(self, world: &mut World, who: EntityId) -> Result<(), Self::Refused>;
}

/// One ask as it travels and as a tick's input holds it: its bytes, of the kind that reads them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    /// Its number among the asks of whoever made it, counted from 1: what tells it from every other
    /// however often it is sent, and what its answer names it by.
    pub serial: u32,
    /// Which kind of ask it is ([`kind`]).
    pub kind: u32,
    /// The value, as postcard writes it.
    #[serde(with = "crate::bytes")]
    pub body: Vec<u8>,
}

impl Asked {
    /// `ask`, numbered `serial`. Panics on one longer than [`MAX_ASK_BYTES`]: what may be asked is
    /// the rules' own, so that is a programming error.
    pub fn new<T: Ask>(serial: u32, ask: &T) -> Asked {
        let body = postcard::to_allocvec(ask).unwrap_or_else(|e| panic!("ask `{}`: {e}", T::NAME));
        assert!(body.len() <= MAX_ASK_BYTES, "an ask `{}` of {} bytes: at most {MAX_ASK_BYTES}", T::NAME, body.len());
        Asked { serial, kind: kind::<T>(), body }
    }

    /// The value, if it is a `T` and its bytes are one, whole.
    pub fn read<T: Ask>(&self) -> Option<T> {
        (self.kind == kind::<T>()).then(|| read::<T>(&self.body)).flatten()
    }
}

/// The bytes of a `T`, nothing left over; none if they are no `T`.
fn read<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    postcard::take_from_bytes::<T>(bytes).ok().and_then(|(value, rest)| rest.is_empty().then_some(value))
}

/// The number kind `T` goes by on the way: a hash of its name (no two registered kinds share one).
pub fn kind<T: Ask>() -> u32 {
    kind_of(T::NAME)
}

fn kind_of(name: &str) -> u32 {
    integra_math::hash::fnv64(name.as_bytes()) as u32
}

/// An actor's ask in a tick's input ([`TickInput::asks`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActorAsk {
    pub actor: ActorId,
    pub ask: Asked,
}

/// A command as it is sent, with the asks made since the one before it (at most [`MAX_ASKS`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sent<C> {
    pub command: C,
    pub asks: Vec<Asked>,
}

impl<C> From<C> for Sent<C> {
    /// A command nothing was asked with.
    fn from(command: C) -> Sent<C> {
        Sent { command, asks: Vec::new() }
    }
}

impl<C> Sent<C> {
    /// Whether it is within what a command may carry ([`MAX_ASKS`], [`MAX_ASK_BYTES`]).
    pub fn fits(&self) -> bool {
        self.asks.len() <= MAX_ASKS && self.asks.iter().all(|a| a.body.len() <= MAX_ASK_BYTES)
    }

    /// One standing for two: `dropped`, let go of unapplied, and `kept`, the next one applied, their
    /// commands made one by `coalesce` ([`Game::coalesce`](crate::Game::coalesce)). Every ask of
    /// both goes on, in the order made.
    pub fn fold(mut dropped: Sent<C>, kept: Sent<C>, coalesce: impl FnOnce(C, C) -> C) -> Sent<C> {
        dropped.asks.extend(kept.asks);
        Sent { command: coalesce(dropped.command, kept.command), asks: dropped.asks }
    }
}

impl<C> TickInput<C> {
    /// `actor` asks `ask` this tick, after whatever it asked already (numbered after it): for a
    /// driver with no client of its own (a test, a tool).
    pub fn ask<T: Ask>(&mut self, actor: ActorId, ask: &T) {
        let serial = self.asks.iter().filter(|a| a.actor == actor).map(|a| a.ask.serial).max().unwrap_or(0) + 1;
        self.add_ask(actor, Asked::new(serial, ask));
    }

    /// What `actor` sent for this tick: its command, and the asks that came with it.
    pub fn set_sent(&mut self, actor: ActorId, sent: Sent<C>) {
        self.set_command(actor, sent.command);
        for ask in sent.asks {
            self.add_ask(actor, ask);
        }
    }

    /// `actor`'s `ask`, after those it has here already: the list stays sorted by actor, each one's
    /// in the order asked.
    pub fn add_ask(&mut self, actor: ActorId, ask: Asked) {
        let at = self.asks.partition_point(|a| a.actor <= actor);
        self.asks.insert(at, ActorAsk { actor, ask });
    }
}

/// The most bytes a refusal ([`Ask::Refused`]) may be in memory.
pub const MAX_REFUSED_BYTES: usize = 16;

/// The bytes of a refusal an [`Answered`] holds: more than postcard makes of
/// [`MAX_REFUSED_BYTES`] (at worst 3 for every 2, of 16-bit numbers).
const WHY: usize = 32;

/// What became of an ask, told to whoever asked it alone ([`Signal::OWN`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Answered {
    /// Whom it was carried out for.
    pub who: EntityId,
    /// The ask's kind ([`kind`]) and number ([`Asked::serial`]).
    pub kind: u32,
    pub serial: u32,
    /// How many bytes of `why` say why it was refused; none: it was done.
    len: u32,
    unused: u32,
    why: [u8; WHY],
}

impl Signal for Answered {
    const NAME: &'static str = "integra.Answered";
    const OWN: bool = true;

    fn parties(&self) -> [EntityId; 2] {
        [self.who, EntityId::NONE]
    }
}

impl Answered {
    fn new<T: Ask>(who: EntityId, serial: u32, done: Result<(), T::Refused>) -> Answered {
        const {
            assert!(size_of::<T::Refused>() <= MAX_REFUSED_BYTES, "a refusal says which reason, nothing more");
        }
        let mut answer = Answered { who, kind: kind::<T>(), serial, len: 0, unused: 0, why: [0; WHY] };
        if let Err(refused) = done {
            // A tag of its own first, so a refusal of a type with no bytes is one still.
            let written = postcard::to_slice(&(true, refused), &mut answer.why).expect("a refusal fits an answer");
            answer.len = written.len() as u32;
        }
        answer
    }

    /// Whether it was done.
    pub fn done(&self) -> bool {
        self.len == 0
    }

    /// What became of it, if it was a `T`: done, or why not.
    pub fn of<T: Ask>(&self) -> Option<Result<(), T::Refused>> {
        if self.kind != kind::<T>() {
            return None;
        }
        if self.done() {
            return Some(Ok(()));
        }
        read::<(bool, T::Refused)>(self.why.get(..self.len as usize)?).map(|(_, refused)| Err(refused))
    }
}

/// What the schema knows about one kind of ask ([`Schema::asks`](crate::Schema::asks)).
pub struct AskInfo {
    pub name: &'static str,
    pub version: u32,
    /// The number it goes by ([`kind`]).
    pub kind: u32,
    /// A hash of its variants, their fields and its size: two builds that would read each other's
    /// asks as something else differ in it.
    pub(crate) shape: u64,
    /// What it may be, by the names of its variants or fields: for tools.
    pub says: &'static [&'static str],
    to_json: fn(&[u8]) -> Value,
    from_json: fn(&Value) -> Result<Vec<u8>, String>,
    refused: fn(&Answered) -> Value,
}

impl AskInfo {
    pub(crate) fn of<T: Ask>() -> AskInfo {
        let (names, shape) = shape::of::<T>();
        AskInfo {
            name: T::NAME,
            version: T::VERSION,
            kind: kind::<T>(),
            shape,
            says: names,
            to_json: |bytes| read::<T>(bytes).and_then(|v| serde_json::to_value(v).ok()).unwrap_or(Value::Null),
            from_json: |value| {
                let ask: T = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
                let bytes = postcard::to_allocvec(&ask).map_err(|e| e.to_string())?;
                if bytes.len() > MAX_ASK_BYTES {
                    return Err(format!("{} bytes: at most {MAX_ASK_BYTES}", bytes.len()));
                }
                Ok(bytes)
            },
            refused: |answer| match answer.of::<T>() {
                Some(Err(refused)) => serde_json::to_value(refused).unwrap_or(Value::Null),
                _ => Value::Null,
            },
        }
    }

    /// An ask of this kind held as `bytes`, as JSON (null: they are none).
    pub fn json(&self, bytes: &[u8]) -> Value {
        (self.to_json)(bytes)
    }

    /// The ask of this kind `value` says, numbered `serial`.
    pub fn parse(&self, serial: u32, value: &Value) -> Result<Asked, String> {
        let body = (self.from_json)(value).map_err(|e| format!("`{}`: {e}", self.name))?;
        Ok(Asked { serial, kind: self.kind, body })
    }

    /// What an answer to an ask of this kind says, as JSON: `{ "done": true }`, or `{ "done": false,
    /// "refused": why }`.
    pub fn answer(&self, answer: &Answered) -> Value {
        match answer.done() {
            true => serde_json::json!({ "done": true }),
            false => serde_json::json!({ "done": false, "refused": (self.refused)(answer) }),
        }
    }

    /// Everything about its shape that two builds must agree on.
    pub(crate) fn fingerprint(&self, hash: &mut Fnv64) {
        hash.write(b"ask");
        hash.write(self.name.as_bytes());
        hash.write(&self.version.to_le_bytes());
        hash.write(&self.shape.to_le_bytes());
    }
}

/// Whom an actor's asks are carried out for ([`Rules::askers`](crate::Rules::askers)).
pub type Asker = fn(&World, ActorId) -> Option<EntityId>;

/// The system of kind `T`: every ask of it in the tick's input, by actor and then in the order
/// asked, carried out and answered.
pub(crate) fn carry_out<T: Ask, C>(world: &mut World, input: &TickInput<C>) {
    if input.asks.is_empty() {
        return;
    }
    let kind = kind::<T>();
    for ActorAsk { actor, ask } in input.asks.iter().filter(|a| a.ask.kind == kind) {
        let asker = world.schema().asker().expect("a schema with asks says who asks");
        let (Some(who), Some(value)) = (asker(world, *actor), ask.read::<T>()) else { continue };
        let done = value.carry_out(world, who);
        world.emit(Answered::new::<T>(who, ask.serial, done));
    }
}

impl World {
    /// What became of the asks of kind `T` the last tick carried out, in the order they were: whom
    /// each was for, and whether it was done or why not.
    pub fn answers<T: Ask>(&self) -> impl Iterator<Item = (EntityId, Result<(), T::Refused>)> + '_ {
        self.emitted::<Answered>().filter_map(|a| Some((a.who, a.of::<T>()?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    enum Trade {
        Buy { what: u32, for_price: u32 },
        Leave,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    enum Short {
        Coins { needs: u32 },
        Shut,
    }

    impl Ask for Trade {
        const NAME: &'static str = "test.Trade";
        type Refused = Short;

        fn carry_out(self, _: &mut World, _: EntityId) -> Result<(), Short> {
            Ok(())
        }
    }

    #[test]
    fn an_ask_is_read_back_as_its_kind_whole_or_not_at_all() {
        let buy = Trade::Buy { what: 7, for_price: 300 };
        let asked = Asked::new(4, &buy);
        assert_eq!((asked.serial, asked.read::<Trade>()), (4, Some(buy)));
        let cut = Asked { body: asked.body[..asked.body.len() - 1].to_vec(), ..asked.clone() };
        assert_eq!(cut.read::<Trade>(), None, "bytes missing");
        let long = Asked { body: [asked.body.clone(), vec![0]].concat(), ..asked.clone() };
        assert_eq!(long.read::<Trade>(), None, "bytes left over");
        assert_eq!(Asked { kind: asked.kind ^ 1, ..asked }.read::<Trade>(), None, "another kind");
    }

    #[test]
    fn an_answer_says_done_or_the_reason_itself() {
        let who = EntityId(3);
        let done = Answered::new::<Trade>(who, 1, Ok(()));
        assert!(done.done());
        assert_eq!(done.of::<Trade>(), Some(Ok(())));
        for why in [Short::Coins { needs: u32::MAX }, Short::Shut] {
            let refused = Answered::new::<Trade>(who, 2, Err(why));
            assert!(!refused.done());
            assert_eq!(refused.of::<Trade>(), Some(Err(why)));
        }
    }

    #[test]
    fn folding_two_commands_loses_no_ask() {
        let sent = |command, serials: &[u32]| Sent {
            command,
            asks: serials.iter().map(|&s| Asked::new(s, &Trade::Leave)).collect(),
        };
        let folded = Sent::fold(sent(1u32, &[1, 2]), sent(4, &[3]), |a, b| a | b);
        assert_eq!(folded.command, 5);
        assert_eq!(folded.asks.iter().map(|a| a.serial).collect::<Vec<_>>(), [1, 2, 3]);
    }

    #[test]
    fn a_ticks_asks_are_by_actor_each_in_its_order() {
        let mut input = TickInput::<u32>::new(0);
        input.ask(ActorId(2), &Trade::Leave);
        input.ask(ActorId(1), &Trade::Leave);
        input.ask(ActorId(2), &Trade::Buy { what: 1, for_price: 2 });
        let order: Vec<(u32, u32)> = input.asks.iter().map(|a| (a.actor.0, a.ask.serial)).collect();
        assert_eq!(order, [(1, 1), (2, 1), (2, 2)]);
    }

    #[test]
    fn tools_write_and_read_an_ask_as_json() {
        let info = AskInfo::of::<Trade>();
        assert_eq!(info.says, ["Buy", "Leave"]);
        let value = serde_json::json!({ "Buy": { "what": 7, "for_price": 300 } });
        let asked = info.parse(1, &value).unwrap();
        assert_eq!(asked.read::<Trade>(), Some(Trade::Buy { what: 7, for_price: 300 }));
        assert_eq!(info.json(&asked.body), value);
        assert!(info.parse(1, &serde_json::json!({ "Steal": 1 })).unwrap_err().contains("test.Trade"));
        let refused = Answered::new::<Trade>(EntityId(3), 1, Err(Short::Coins { needs: 5 }));
        assert_eq!(info.answer(&refused), serde_json::json!({ "done": false, "refused": { "Coins": { "needs": 5 } } }));
    }

    #[test]
    fn a_change_of_shape_changes_the_fingerprint() {
        #[derive(Serialize, Deserialize)]
        enum Trade2 {
            Leave,
            Buy { what: u32, for_price: u32 },
        }
        let (names, shape) = shape::of::<Trade2>();
        assert_eq!(names, ["Leave", "Buy"]);
        assert_ne!(shape, AskInfo::of::<Trade>().shape, "its variants in another order are other bytes");
    }
}
