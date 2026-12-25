//! Moves as data: what a move is ([`Move`]), the graph of them an actor swings ([`Moveset`]), and
//! how both are read from a file ([`Moveset::parse`]).
//!
//! A move is **ordered phases** ([`Phase`]: a duration in ticks, or held open while its input is,
//! and tags), **windows anchored in them** ([`Anchor`]: when it hits, [`Hit`]; from when its
//! string's next move may cut it short, [`Move::cancel`]; from when a press for that next move is
//! kept, [`Buffer`]), an optional **charge** ([`Charge`]: a held phase with its least, full and
//! longest hold), a **root-motion carry** ([`Carry`]: metres over a pace curve), named **cues**
//! ([`Cue`]: what presentation keys on, as an animation's notifies), and **branches** to the moves
//! that may follow it by input ([`Move::then`]) or that it turns into while its input is held
//! ([`Hold`]).
//!
//! **Durations follow a tempo.** A duration ([`Duration`]) is whole ticks as its file wrote them,
//! optionally on a named tempo channel: the host resolves it ([`Tempo`]) against what that channel
//! plays at now (a world's pace, an upgrade that makes a weapon quicker), so every frame of a move
//! scales with the one number its file times it by. [`Rated`] is the usual rule: written ticks
//! times what the channel plays at over what it was written against, rounded half up, exactly
//! (integer arithmetic).
//!
//! **Names are the host's.** Tags, inputs and tempo channels are words in the file, bits and
//! indices in the rules: the host hands its [`Vocabulary`] to the parser, which refuses a word
//! it does not know. A hit carries the host's own data beside its shape and knock (`E`, read from
//! the same object), so a game says what else a hit does without this module knowing it.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

use crate::timeline::Struck;

/// A move's index in its [`Moveset`].
pub type MoveId = u16;

/// The words a moveset's file may use, as the host names them: its tags (bit `i` is `tags[i]`),
/// its inputs (index `i` is `inputs[i]`) and its tempo channels (index `i` is `tempos[i]`).
#[derive(Clone, Copy, Debug)]
pub struct Vocabulary<'a> {
    pub tags: &'a [&'a str],
    pub inputs: &'a [&'a str],
    pub tempos: &'a [&'a str],
}

/// A number of ticks as written, and the tempo channel it follows (none: it is played as
/// written). Read from a bare number or `{ "ticks": n, "tempo": "name" }`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Duration {
    pub ticks: u32,
    pub tempo: Option<u8>,
}

impl Duration {
    pub const fn ticks(ticks: u32) -> Duration {
        Duration { ticks, tempo: None }
    }

    /// As `tempo` plays it.
    pub fn of(self, tempo: &impl Tempo) -> u32 {
        match self.tempo {
            None => self.ticks,
            Some(channel) => tempo.ticks(channel, self.ticks),
        }
    }
}

/// How a host plays a [`Duration`] written on a tempo channel: ticks as written, to ticks now.
pub trait Tempo {
    fn ticks(&self, channel: u8, written: u32) -> u32;
}

/// Every channel played as written.
impl Tempo for () {
    fn ticks(&self, _: u8, written: u32) -> u32 {
        written
    }
}

/// The usual tempo: channel `i` plays at `now[i]` ticks what was written against `base[i]`, so
/// `written` ticks play `written * now / base`, rounded half up, exactly, never under one tick
/// (none written stays none). A channel with no base plays as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rated<const N: usize> {
    pub now: [u32; N],
    pub base: [u32; N],
}

impl<const N: usize> Tempo for Rated<N> {
    fn ticks(&self, channel: u8, written: u32) -> u32 {
        let i = channel as usize;
        let (Some(&now), Some(&base)) = (self.now.get(i), self.base.get(i)) else { return written };
        rate(written, now, base)
    }
}

/// `written` ticks at `now` over `base`, rounded half up, exactly; at least one unless none was
/// written; as written with no base.
pub fn rate(written: u32, now: u32, base: u32) -> u32 {
    if written == 0 || base == 0 {
        return written;
    }
    let (scaled, base) = (written as u64 * now as u64, base as u64);
    let ticks = scaled / base + (scaled % base * 2 >= base) as u64;
    (ticks.min(u32::MAX as u64) as u32).max(1)
}

/// A moment of a move, in one of its phases: some ticks after the phase begins, some before its
/// last tick ends (`end`), or a share of the way through it, rounded up. Never past the phase's
/// last tick. A phase of no ticks has every moment in it as it is entered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub phase: u8,
    pub at: Offset,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Offset {
    /// This many ticks after the phase begins.
    From(Duration),
    /// This many ticks before its last tick (0: its last tick).
    End(Duration),
    /// This share of the way through it, rounded up.
    Share(f32),
}

impl Anchor {
    /// Ticks after its phase begins, for a phase of `length` ticks (`tempo` playing durations):
    /// within `0..length` (0 for a phase of none).
    pub fn offset(&self, length: u32, tempo: &impl Tempo) -> u32 {
        let last = length.saturating_sub(1);
        match self.at {
            Offset::From(d) => d.of(tempo).min(last),
            Offset::End(d) => last.saturating_sub(d.of(tempo)),
            Offset::Share(s) => ((length as f32 * s).ceil().max(0.0) as u32).min(last),
        }
    }
}

/// One phase of a move: how long it lasts, or held (it lasts while its input is held, as a
/// [`Charge`] says), and the tags it carries while it lasts.
#[derive(Clone, Debug, PartialEq)]
pub struct Phase {
    pub name: String,
    pub ticks: Duration,
    pub held: bool,
    pub tags: u32,
}

/// What a hit strikes, around its actor along its way (the host scales it: shares of a weapon's
/// reach, say): a sector of `reach` and `spread` radians either side; a disc of `radius`; a lane
/// `length` long, `half` either side; a capsule `length` long and `radius` round its line.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Sector { reach: f32, spread: f32 },
    Disc { radius: f32 },
    Lane { length: f32, half: f32 },
    Capsule { length: f32, radius: f32 },
}

/// How a hit throws whom it strikes: `push` along its way, `side` across it (towards the actor's
/// left 1, its right -1), `lift` up (each the host's units: shares of a weapon's push, metres).
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Knock {
    pub push: f32,
    pub side: f32,
    pub lift: f32,
}

/// A hit window: from `at` until `until` (inclusive; `at` alone: one tick) it strikes `shape`
/// (none: what strikes is the host's), each victim once per `group` ([`crate::Struck`]), throwing
/// them as `knock` says, carrying `tags` and the host's own `extra`.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit<E> {
    pub at: Anchor,
    pub until: Option<Anchor>,
    pub group: u8,
    pub shape: Option<Shape>,
    pub knock: Knock,
    pub tags: u32,
    pub extra: E,
}

/// A named moment of a move, for whoever shows it (a swing's whoosh, a footfall, a hit-stop):
/// presentation's, never a rule's.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub at: Anchor,
    pub name: String,
}

/// A held phase's charge: it lasts while its input is held and at least `least` ticks; held
/// `full`, it is whole; held `keep` past full, it lets itself go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Charge {
    pub phase: u8,
    pub full: Duration,
    pub least: Duration,
    pub keep: Duration,
}

/// When a press for the move after this one is kept, to be taken the moment that move may begin
/// (fighting games' input buffer): from `from` on, as long as the move has a next; and within
/// `near` ticks of the actor being free. `forfeit`: a press sooner than either is not kept, and
/// none after it until the actor is free (a press on the beat, never a mash); else a press sooner
/// is only not kept.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Buffer {
    pub from: Option<Anchor>,
    pub near: u32,
    pub forfeit: bool,
}

/// A branch of the graph: `input` leads to move `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Branch {
    pub input: u8,
    pub to: MoveId,
}

/// A move held into another: begun by `input` and held `after` ticks from its start, while it is
/// still in phase `phase` (none: whichever its phase, and once it is over too, its input still held
/// and nothing begun since), it turns into move `to` (a blow held into its charge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hold {
    pub input: u8,
    pub phase: Option<u8>,
    pub after: Duration,
    pub to: MoveId,
}

/// One moment of a carry's pace: `at` is when in the move (0 as it begins, 1 as its first phase
/// ends, 2 as its second does; between, shares of each) and `speed` how fast it carries then, in
/// the curve's own units (the whole runs `travel`), straight between one moment and the next.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Pace {
    pub at: f32,
    pub speed: f32,
}

/// Root motion: `travel` metres along the actor's way over the move, run at `pace`.
#[derive(Clone, Debug, PartialEq)]
pub struct Carry {
    pub travel: f32,
    pub pace: Vec<Pace>,
}

impl Carry {
    /// How far it has run `t` ticks after it begins, as a share of its whole, its first phase
    /// `first` ticks long and its second `second` ([`Pace::at`]).
    pub fn share(&self, first: u32, second: u32, t: f32) -> f32 {
        let (so_far, whole) = run(&self.pace, first, second, t);
        if whole > 0.0 { (so_far / whole).clamp(0.0, 1.0) } else { 1.0 }
    }

    /// How far its pace runs in all, in its own units (the area under it), its phases `first`
    /// and `second` ticks long.
    pub fn whole(&self, first: u32, second: u32) -> f32 {
        run(&self.pace, first, second, 0.0).1
    }
}

/// A pace (`[Pace]`, over phases `first` and `second` ticks long), `t` ticks in: how far it has
/// run and how far it runs in all.
pub fn run(pace: &[Pace], first: u32, second: u32, t: f32) -> (f32, f32) {
    let tick = |at: f32| if at <= 1.0 { at * first as f32 } else { first as f32 + (at - 1.0) * second as f32 };
    let (mut whole, mut so_far) = (0.0, 0.0);
    for w in pace.windows(2) {
        let (ta, tb) = (tick(w[0].at), tick(w[1].at));
        let speed = |to: f32| {
            let u = if tb > ta { ((to - ta) / (tb - ta)).clamp(0.0, 1.0) } else { 1.0 };
            w[0].speed + (w[1].speed - w[0].speed) * u
        };
        let area = |to: f32| (w[0].speed + speed(to)) * 0.5 * (to.clamp(ta, tb) - ta);
        whole += area(tb);
        so_far += area(t);
    }
    (so_far, whole)
}

/// One move (see the module docs). `E` is what the host reads of each hit beside its shape and
/// knock.
#[derive(Clone, Debug, PartialEq)]
pub struct Move<E> {
    pub name: String,
    pub phases: Vec<Phase>,
    pub hits: Vec<Hit<E>>,
    pub cues: Vec<Cue>,
    /// From when its string's next move may begin, cutting it short (none: only once it is over).
    pub cancel: Option<Anchor>,
    pub buffer: Buffer,
    pub charge: Option<Charge>,
    pub carry: Option<Carry>,
    /// What may follow it, by input, while its string goes on ([`Moveset::link`]); none: it ends
    /// its string.
    pub then: Vec<Branch>,
    pub holds: Vec<Hold>,
    /// Tags it carries throughout, beside its phases'.
    pub tags: u32,
}

impl<E> Move<E> {
    /// Whether it ends its string: nothing follows it.
    pub fn ends(&self) -> bool {
        self.then.is_empty()
    }

    /// The move input `input` swings after it, while its string goes on.
    pub fn next(&self, input: u8) -> Option<MoveId> {
        self.then.iter().find(|b| b.input == input).map(|b| b.to)
    }

    /// Phase `phase`'s ticks as `tempo` plays them (0 for a held one: it lasts while held).
    pub fn length(&self, phase: u8, tempo: &impl Tempo) -> u32 {
        self.phases.get(phase as usize).filter(|p| !p.held).map_or(0, |p| p.ticks.of(tempo))
    }

    /// The tags it carries in phase `phase` (its own and the phase's).
    pub fn tags_in(&self, phase: u8) -> u32 {
        self.tags | self.phases.get(phase as usize).map_or(0, |p| p.tags)
    }

    /// The first of its phases carrying any of `tags`.
    pub fn phase_tagged(&self, tags: u32) -> Option<u8> {
        self.phases.iter().position(|p| p.tags & tags != 0).map(|i| i as u8)
    }

    /// The phase called `name`.
    pub fn phase_named(&self, name: &str) -> Option<u8> {
        self.phases.iter().position(|p| p.name == name).map(|i| i as u8)
    }

    /// How many ticks it takes from its start until phase `phase` begins, every phase before as
    /// `tempo` plays it (a held one counted as none).
    pub fn until(&self, phase: u8, tempo: &impl Tempo) -> u32 {
        (0..phase.min(self.phases.len() as u8)).map(|p| self.length(p, tempo)).sum()
    }

    /// How many ticks it takes from its start until its first hit lands (the tick it lands on
    /// counted: its startup), as `tempo` plays it; none without a hit.
    pub fn startup(&self, tempo: &impl Tempo) -> Option<u32> {
        let hit = self.hits.first()?;
        let length = self.length(hit.at.phase, tempo);
        Some(self.until(hit.at.phase, tempo) + hit.at.offset(length, tempo) + 1)
    }

    /// Its whole length as `tempo` plays it (its held phases as none).
    pub fn total(&self, tempo: &impl Tempo) -> u32 {
        self.until(self.phases.len() as u8, tempo)
    }
}

/// A graph of moves (see the module docs): the moves, the move each input opens a string with,
/// and how long a string goes on past a move's landing for the next to follow it (`link`).
#[derive(Clone, Debug, PartialEq)]
pub struct Moveset<E> {
    pub moves: Vec<Move<E>>,
    pub openers: Vec<Branch>,
    pub link: Duration,
}

impl<E> Default for Moveset<E> {
    fn default() -> Self {
        Moveset { moves: Vec::new(), openers: Vec::new(), link: Duration::default() }
    }
}

impl<E> Moveset<E> {
    pub fn get(&self, id: MoveId) -> Option<&Move<E>> {
        self.moves.get(id as usize)
    }

    /// The move called `name`.
    pub fn id(&self, name: &str) -> Option<MoveId> {
        self.moves.iter().position(|m| m.name == name).map(|i| i as MoveId)
    }

    /// The move input `input` opens a string with.
    pub fn opener(&self, input: u8) -> Option<MoveId> {
        self.openers.iter().find(|b| b.input == input).map(|b| b.to)
    }

    /// The moves of the string `inputs` presses swing from a stand, each at its last one's cancel,
    /// as far as a move that ends it.
    pub fn string(&self, inputs: &[u8]) -> Vec<MoveId> {
        let mut out: Vec<MoveId> = Vec::new();
        for &input in inputs {
            let next = match out.last().and_then(|&m| self.get(m)) {
                // A move that ends its string ends this one.
                Some(last) if last.ends() => break,
                Some(last) => last.next(input),
                None => self.opener(input),
            };
            match next {
                Some(m) => out.push(m),
                None => break,
            }
        }
        out
    }

    /// How long the string `inputs` presses swing takes from a stand, each move begun at its last
    /// one's cancel (or once it is over), as `tempo` plays it: until its last move is over.
    pub fn string_ticks(&self, inputs: &[u8], tempo: &impl Tempo) -> u32 {
        let moves = self.string(inputs);
        let mut total = 0;
        for (i, &id) in moves.iter().enumerate() {
            let m = &self.moves[id as usize];
            let cut = (i + 1 < moves.len()).then_some(m.cancel).flatten().map(|c| {
                let length = m.length(c.phase, tempo);
                m.until(c.phase, tempo) + c.offset(length, tempo)
            });
            total += cut.unwrap_or_else(|| m.total(tempo));
        }
        total
    }

    /// Parse a moveset from its file's object (see [`MovesetFile`] for the form), naming its tags,
    /// inputs and tempo channels in `words`.
    pub fn parse(value: &Value, words: &Vocabulary<'_>) -> Result<Moveset<E>, String>
    where
        E: DeserializeOwned,
    {
        let file: MovesetFile =
            serde_json::from_value(value.clone()).map_err(|e| format!("moves: {e}"))?;
        file.compile(words)
    }

    /// What is wrong with it, if anything: more moves than a [`Timeline`](crate::Timeline) tells
    /// apart (it keeps its move plus one), a move with no phase, or more hits or cues than a
    /// [`Step`](crate::Step) tells apart, a hit of a group past those a [`Struck`] does, a charge
    /// on a phase that is not held (or a held phase with no charge), a branch to no move, an anchor
    /// past its phases, a pace that goes back in time.
    pub fn check(&self) -> Result<(), String> {
        let count = self.moves.len();
        if count > MoveId::MAX as usize {
            return Err(format!("{count} moves, more than the {} there can be", MoveId::MAX));
        }
        let to = |b: &Branch, from: &str| {
            if (b.to as usize) < count { Ok(()) } else { Err(format!("{from}: a branch to move {} of {count}", b.to)) }
        };
        for b in &self.openers {
            to(b, "openers")?;
        }
        for m in &self.moves {
            let n = &m.name;
            if m.phases.is_empty() {
                return Err(format!("move `{n}` has no phase"));
            }
            if m.phases.len() > 255 || m.hits.len() > 32 || m.cues.len() > 32 {
                return Err(format!("move `{n}` has more than 255 phases, 32 hits or 32 cues"));
            }
            let phases = m.phases.len() as u8;
            let anchor = |a: &Anchor, what: &str| {
                if a.phase < phases { Ok(()) } else { Err(format!("move `{n}`: {what} in phase {} of {phases}", a.phase)) }
            };
            for h in &m.hits {
                anchor(&h.at, "a hit")?;
                if let Some(u) = &h.until {
                    anchor(u, "a hit's end")?;
                }
                if h.group >= Struck::GROUPS {
                    return Err(format!("move `{n}`: a hit of group {} of the {} there are", h.group, Struck::GROUPS));
                }
            }
            for c in &m.cues {
                anchor(&c.at, "a cue")?;
            }
            if let Some(c) = &m.cancel {
                anchor(c, "its cancel")?;
            }
            if let Some(b) = &m.buffer.from {
                anchor(b, "its buffer")?;
            }
            for (i, p) in m.phases.iter().enumerate() {
                let charged = m.charge.is_some_and(|c| c.phase as usize == i);
                if p.held != charged {
                    return Err(format!("move `{n}`: phase `{}` is held without a charge, or charged unheld", p.name));
                }
            }
            if m.carry.as_ref().is_some_and(|c| !c.pace.is_sorted_by(|a, b| a.at <= b.at)) {
                return Err(format!("move `{n}`: its pace goes back in time"));
            }
            for b in &m.then {
                to(b, n)?;
            }
            for h in &m.holds {
                to(&Branch { input: h.input, to: h.to }, n)?;
                if let Some(phase) = h.phase.filter(|&p| p >= phases) {
                    return Err(format!("move `{n}`: a hold in phase {phase} of {phases}"));
                }
            }
        }
        Ok(())
    }
}

// The file's form: words where the rules have bits and indices.

/// A moveset as its file writes it:
///
/// ```json
/// { "openers": { "primary": "cut", "secondary": "descend" },
///   "link": { "ticks": 46, "tempo": "window" },
///   "moves": [
///     { "name": "cut",
///       "phases": [ { "name": "startup", "ticks": { "ticks": 12, "tempo": "startup" }, "tags": ["striking"] },
///                   { "name": "recovery", "ticks": { "ticks": 36, "tempo": "gap" } } ],
///       "hits": [ { "at": { "phase": "startup", "end": 0 }, "shape": { "sector": { "reach": 1.0, "spread": 1.0 } },
///                   "push": 0.45, "side": 1.0 } ],
///       "cancel": { "phase": "recovery", "from": { "ticks": 8, "tempo": "gap" } },
///       "buffer": { "from": { "phase": "startup", "share": 0.5 }, "near": 10 },
///       "carry": { "travel": 1.15, "pace": [[0.0, 4.0], [1.0, 2.0], [2.0, 0.2]] },
///       "then": { "primary": "backcut", "secondary": "ascend" },
///       "holds": [ { "input": "primary", "after": { "ticks": 12, "tempo": "least" }, "into": "iai" } ] } ] }
/// ```
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovesetFile {
    #[serde(default)]
    openers: BTreeMap<String, String>,
    #[serde(default)]
    link: Option<DurationFile>,
    moves: Vec<MoveFile>,
}

#[derive(Deserialize, Clone)]
#[serde(untagged)]
enum DurationFile {
    Ticks(u32),
    Tempo { ticks: u32, tempo: Option<String> },
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct AnchorFile {
    phase: String,
    #[serde(default)]
    from: Option<DurationFile>,
    #[serde(default)]
    end: Option<DurationFile>,
    #[serde(default)]
    share: Option<f32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhaseFile {
    name: String,
    #[serde(default)]
    ticks: Option<DurationFile>,
    #[serde(default)]
    held: bool,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
struct HitFile {
    at: AnchorFile,
    #[serde(default)]
    until: Option<AnchorFile>,
    #[serde(default)]
    group: u8,
    #[serde(default)]
    shape: Option<Shape>,
    #[serde(default)]
    push: f32,
    #[serde(default)]
    side: f32,
    #[serde(default)]
    lift: f32,
    #[serde(default)]
    tags: Vec<String>,
    /// Everything else: the host's ([`Hit::extra`]).
    #[serde(flatten)]
    extra: serde_json::Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CueFile {
    at: AnchorFile,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BufferFile {
    #[serde(default)]
    from: Option<AnchorFile>,
    #[serde(default)]
    near: u32,
    #[serde(default)]
    forfeit: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChargeFile {
    phase: String,
    full: DurationFile,
    least: DurationFile,
    keep: DurationFile,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HoldFile {
    input: String,
    #[serde(default)]
    phase: Option<String>,
    after: DurationFile,
    into: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CarryFile {
    travel: f32,
    pace: Vec<[f32; 2]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveFile {
    name: String,
    phases: Vec<PhaseFile>,
    #[serde(default)]
    hits: Vec<HitFile>,
    #[serde(default)]
    cues: Vec<CueFile>,
    #[serde(default)]
    cancel: Option<AnchorFile>,
    #[serde(default)]
    buffer: Option<BufferFile>,
    #[serde(default)]
    charge: Option<ChargeFile>,
    #[serde(default)]
    carry: Option<CarryFile>,
    #[serde(default)]
    then: BTreeMap<String, String>,
    #[serde(default)]
    holds: Vec<HoldFile>,
    #[serde(default)]
    tags: Vec<String>,
}

/// `r`, its error said to be move `name`'s.
fn within<T>(name: &str, r: Result<T, String>) -> Result<T, String> {
    r.map_err(|why| format!("move `{name}`: {why}"))
}

/// Index of `word` in `list`, or why not (`what` it should have been).
fn word<T: TryFrom<usize>>(list: &[&str], word: &str, what: &str) -> Result<T, String> {
    let index = list.iter().position(|w| *w == word).ok_or_else(|| format!("no {what} `{word}`"))?;
    index.try_into().map_err(|_| format!("{what} `{word}` is the {index}th, more than are told apart"))
}

fn tags(words: &Vocabulary<'_>, names: &[String]) -> Result<u32, String> {
    names.iter().try_fold(0u32, |bits, n| {
        let bit = 1u32.checked_shl(word(words.tags, n, "tag")?);
        Ok(bits | bit.ok_or_else(|| format!("tag `{n}` is past the 32 there can be"))?)
    })
}

impl DurationFile {
    fn compile(&self, words: &Vocabulary<'_>) -> Result<Duration, String> {
        Ok(match self {
            DurationFile::Ticks(ticks) => Duration::ticks(*ticks),
            DurationFile::Tempo { ticks, tempo } => Duration {
                ticks: *ticks,
                tempo: tempo.as_deref().map(|t| word(words.tempos, t, "tempo")).transpose()?,
            },
        })
    }
}

impl MovesetFile {
    fn compile<E: DeserializeOwned>(self, words: &Vocabulary<'_>) -> Result<Moveset<E>, String> {
        let names: Vec<&str> = self.moves.iter().map(|m| m.name.as_str()).collect();
        let id = |name: &str| word::<MoveId>(&names, name, "move");
        let branches = |map: &BTreeMap<String, String>| -> Result<Vec<Branch>, String> {
            map.iter().map(|(input, to)| Ok(Branch { input: word(words.inputs, input, "input")?, to: id(to)? })).collect()
        };
        let mut moves = Vec::with_capacity(self.moves.len());
        for m in &self.moves {
            let phase_names: Vec<&str> = m.phases.iter().map(|p| p.name.as_str()).collect();
            let anchor = |a: &AnchorFile| -> Result<Anchor, String> {
                let phase = word(&phase_names, &a.phase, "phase")?;
                let at = match (&a.from, &a.end, a.share) {
                    (Some(d), None, None) => Offset::From(d.compile(words)?),
                    (None, Some(d), None) => Offset::End(d.compile(words)?),
                    (None, None, Some(s)) => Offset::Share(s),
                    (None, None, None) => Offset::From(Duration::ticks(0)),
                    _ => return Err(format!("an anchor in `{}` says more than one of from, end and share", a.phase)),
                };
                Ok(Anchor { phase, at })
            };
            let phases = within(&m.name, 
                m.phases
                    .iter()
                    .map(|p| {
                        Ok(Phase {
                            name: p.name.clone(),
                            ticks: p.ticks.as_ref().map(|d| d.compile(words)).transpose()?.unwrap_or_default(),
                            held: p.held,
                            tags: tags(words, &p.tags)?,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>(),
            )?;
            let hits = within(&m.name, 
                m.hits
                    .iter()
                    .map(|h| {
                        let extra = serde_json::from_value(Value::Object(h.extra.clone()))
                            .map_err(|e| format!("a hit: {e}"))?;
                        Ok(Hit {
                            at: anchor(&h.at)?,
                            until: h.until.as_ref().map(&anchor).transpose()?,
                            group: h.group,
                            shape: h.shape,
                            knock: Knock { push: h.push, side: h.side, lift: h.lift },
                            tags: tags(words, &h.tags)?,
                            extra,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>(),
            )?;
            let cues = within(&m.name, 
                m.cues.iter().map(|c| Ok(Cue { at: anchor(&c.at)?, name: c.name.clone() })).collect::<Result<_, String>>(),
            )?;
            let buffer = match &m.buffer {
                None => Buffer::default(),
                Some(b) => Buffer {
                    from: within(&m.name, b.from.as_ref().map(&anchor).transpose())?,
                    near: b.near,
                    forfeit: b.forfeit,
                },
            };
            let charge = within(&m.name, 
                m.charge
                    .as_ref()
                    .map(|c| {
                        Ok(Charge {
                            phase: word(&phase_names, &c.phase, "phase")?,
                            full: c.full.compile(words)?,
                            least: c.least.compile(words)?,
                            keep: c.keep.compile(words)?,
                        })
                    })
                    .transpose(),
            )?;
            let holds = within(&m.name, 
                m.holds
                    .iter()
                    .map(|h| {
                        Ok(Hold {
                            input: word(words.inputs, &h.input, "input")?,
                            phase: h.phase.as_deref().map(|p| word(&phase_names, p, "phase")).transpose()?,
                            after: h.after.compile(words)?,
                            to: id(&h.into)?,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>(),
            )?;
            moves.push(Move {
                name: m.name.clone(),
                phases,
                hits,
                cues,
                cancel: within(&m.name, m.cancel.as_ref().map(&anchor).transpose())?,
                buffer,
                charge,
                carry: m.carry.as_ref().map(|c| Carry {
                    travel: c.travel,
                    pace: c.pace.iter().map(|&[at, speed]| Pace { at, speed }).collect(),
                }),
                then: within(&m.name, branches(&m.then))?,
                holds,
                tags: within(&m.name, tags(words, &m.tags))?,
            });
        }
        let set = Moveset {
            moves,
            openers: branches(&self.openers)?,
            link: self.link.as_ref().map(|d| d.compile(words)).transpose()?.unwrap_or_default(),
        };
        set.check()?;
        Ok(set)
    }
}
