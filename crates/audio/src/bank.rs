//! Sounds as data. A game writes a [`Library`] (JSON): its **buses** (what the player sets the
//! volume of, and whether they are heard in the world), its **sounds** (which recipe and how many
//! variants of it, or which recordings; which bus, how loud and how varied, how they spread and
//! how much they matter, whom they duck) and the **recipes** they are made from ([`Recipe`]), and
//! **events**: the names its code fires (`"step.grass"`), so what an event sounds like is changed
//! in the data, not the code. An event names one sound, several (one drawn at random), or
//! **layers** ([`LayerDef`]): every layer is one more sound started with the event, each with its
//! own delay, volume, pitch and chance, heard only near the listener (`within`) or only far away
//! (`beyond`), or only by whoever the moment involves (`who`). **Recordings** are
//! the game's to load (this crate does no I/O): the library knows each by name and length
//! ([`Recorded`]) before it is checked, and the game decodes its samples when it has them
//! ([`Preparation::recording`]: FLAC, [`crate::flac`]), so a bank can be checked and played before
//! every recording has been fetched. A [`Bank`] is the library checked and indexed: sounds,
//! buses, samples and events by number, so nothing is looked up by name while the game runs. An
//! event is had by its name ([`Bank::key`]) or by a chain of names tried most particular first
//! ([`Bank::resolve`], [`Chain`]: worked out once, not every frame). A game that fetches its
//! libraries' files as they are wanted adds each to the bank as it comes ([`Bank::add`]) and
//! takes it out once let go ([`Bank::remove`]); what the bank holds keeps its numbers throughout,
//! so a mixer holding samples by them goes on as it was, and an event taken out and added again
//! is the same event. How walls, edges and the corners of a way round take sound away is the
//! library's `hearing` ([`Hearing`], set once, when the bank is made).

use std::collections::BTreeMap;

use integra_math::ease::smoothstep;
use integra_math::hash::fnv64;
use serde::Deserialize;

use crate::chain::{Chain, Kept, Resolved};
use crate::flac;
use crate::mixer::{BUSES, Pcm};
use crate::spatial::{Rolloff, Shape};
use crate::synth::{self, Recipe};
use crate::ways::Hearing;

/// A sound, by its index in the bank.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SoundId(pub u32);

/// An event, by its number in the bank: what its name ([`Bank::key`]) or a chain of names
/// ([`Bank::resolve`]) comes to, kept for the bank's life (an event taken out and added again
/// comes back to its own).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventId(pub u32);

/// What names an event to the bank: its name, its number, or what a chain came to (nothing,
/// unless it came to one).
pub trait EventKey: Copy {
    /// Its number, if the bank has it now.
    fn id(self, bank: &Bank) -> Option<EventId>;
}

impl EventKey for &str {
    fn id(self, bank: &Bank) -> Option<EventId> {
        bank.key(self)
    }
}

impl EventKey for &String {
    fn id(self, bank: &Bank) -> Option<EventId> {
        bank.key(self)
    }
}

impl EventKey for EventId {
    fn id(self, bank: &Bank) -> Option<EventId> {
        bank.events.get(self.0 as usize)?.1.as_ref().map(|_| self)
    }
}

impl EventKey for Option<EventId> {
    fn id(self, bank: &Bank) -> Option<EventId> {
        self?.id(bank)
    }
}

impl EventKey for Resolved {
    fn id(self, bank: &Bank) -> Option<EventId> {
        self.event().id(bank)
    }
}

/// A game's sounds (see the module docs). Several files may be merged into one.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Library {
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub buses: BTreeMap<String, BusDef>,
    #[serde(default)]
    pub sounds: BTreeMap<String, SoundDef>,
    #[serde(default)]
    pub recipes: BTreeMap<String, Recipe>,
    #[serde(default)]
    pub events: BTreeMap<String, EventDef>,
    /// How walls and the ways round them take sound away ([`Hearing`]): one file sets it, or
    /// none (as [`Hearing::default`] has it).
    #[serde(default)]
    pub hearing: Option<Hearing>,
    /// Recorded sounds by name, put here by the game (not part of the JSON): how long each is,
    /// its samples decoded later ([`Preparation::recording`]).
    #[serde(skip)]
    pub recordings: BTreeMap<String, Recorded>,
}

/// What a recording is before its samples are had: its channels, rate and length.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, Deserialize)]
pub struct Recorded {
    pub channels: u8,
    pub rate: f32,
    pub frames: usize,
}

impl Recorded {
    pub fn seconds(&self) -> f32 {
        self.frames as f32 / self.rate.max(1.0)
    }
}

impl Pcm {
    /// What this sound is, as a library knows a recording.
    pub fn recorded(&self) -> Recorded {
        Recorded { channels: self.channels, rate: self.rate, frames: self.frames() }
    }
}

/// One name or several.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Names {
    One(String),
    Many(Vec<String>),
}

impl Names {
    pub fn names(&self) -> &[String] {
        match self {
            Names::One(name) => std::slice::from_ref(name),
            Names::Many(names) => names,
        }
    }
}

/// What an event plays: one sound, one of several drawn at random, or layers.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum EventDef {
    One(String),
    Many(Vec<String>),
    Layered(Layered),
}

/// An event made of layers, all started with it. No layers at all (`"layers": []`) is an event
/// silent on purpose: named, so a caller choosing among keys ([`Bank::names`]) stops at it, and
/// playing nothing.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layered {
    #[serde(default)]
    pub note: String,
    pub layers: Vec<LayerDef>,
}

/// One layer of an event.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerDef {
    #[serde(default)]
    pub note: String,
    /// The sound it plays (one of several, drawn at random).
    pub sound: Names,
    /// Seconds after the event's moment it starts.
    #[serde(default)]
    pub delay: f32,
    /// Times the sound's own volume.
    #[serde(default = "one")]
    pub volume: f32,
    /// Times the sound's own pitch: a number, or a range drawn from.
    #[serde(default = "unit_pitch")]
    pub pitch: Pitch,
    /// How likely it plays at all (0..1).
    #[serde(default = "one")]
    pub chance: f32,
    /// A near layer: full up to the first distance (metres from the listener when the event
    /// starts), silent from the second.
    #[serde(default)]
    pub within: Option<[f32; 2]>,
    /// A far layer: silent up to the first distance, full from the second.
    #[serde(default)]
    pub beyond: Option<[f32; 2]>,
    #[serde(default)]
    pub who: Who,
}

/// A pitch multiplier, or a range one is drawn from.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(untagged)]
pub enum Pitch {
    Fixed(f32),
    Range([f32; 2]),
}

impl Pitch {
    pub fn range(self) -> [f32; 2] {
        match self {
            Pitch::Fixed(p) => [p, p],
            Pitch::Range(r) => r,
        }
    }
}

fn unit_pitch() -> Pitch {
    Pitch::Fixed(1.0)
}

/// Who hears a layer: only an emit that involves the listener ([`crate::Emit::mine`]), only one
/// that does not, or anyone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    Mine,
    Others,
    #[default]
    All,
}

impl Who {
    pub fn hears(self, mine: bool) -> bool {
        match self {
            Who::Mine => mine,
            Who::Others => !mine,
            Who::All => true,
        }
    }
}

/// How a loud sound turns buses down while it rings: by how much on each bus (0..1, scaled by how
/// loud the sound is heard), rising over `attack` seconds from when it is first heard, held for
/// `hold`, recovering over `release`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DuckDef {
    pub buses: BTreeMap<String, f32>,
    #[serde(default)]
    pub attack: f32,
    #[serde(default)]
    pub hold: f32,
    pub release: f32,
}

/// A duck, as the bank keeps it: its depth on every bus, by the mixer's bus number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Duck {
    pub depth: [f32; BUSES],
    pub attack: f32,
    pub hold: f32,
    pub release: f32,
}

/// A layer of an event, checked.
#[derive(Clone, Debug)]
pub struct Layer {
    pub sounds: Vec<SoundId>,
    pub delay: f32,
    pub volume: f32,
    pub pitch: [f32; 2],
    pub chance: f32,
    pub within: Option<[f32; 2]>,
    pub beyond: Option<[f32; 2]>,
    pub who: Who,
}

impl Layer {
    /// How loud it is heard by a listener `distance` metres away (its `within` and `beyond`).
    pub fn reach(&self, distance: f32) -> f32 {
        let near = self.within.map_or(1.0, |[full, silent]| 1.0 - smoothstep(full, silent, distance));
        let far = self.beyond.map_or(1.0, |[silent, full]| smoothstep(silent, full, distance));
        near * far
    }
}

/// An event, checked: its layers, and every sound any of them may make.
#[derive(Clone, Debug)]
struct Event {
    layers: Vec<Layer>,
    sounds: Vec<SoundId>,
}

fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.0
}
fn one_u32() -> u32 {
    1
}
fn unit_range() -> [f32; 2] {
    [1.0, 1.0]
}
fn default_near() -> f32 {
    2.0
}
fn default_far() -> f32 {
    60.0
}
fn default_priority() -> u8 {
    50
}

/// A bus: what a volume slider moves.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusDef {
    #[serde(default)]
    pub note: String,
    /// Heard in the world: its sounds reverberate, slow down with the world's time and pass the
    /// world's filter. The interface is not.
    #[serde(default = "yes")]
    pub world: bool,
    #[serde(default = "one")]
    pub volume: f32,
}

/// A sound.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoundDef {
    #[serde(default)]
    pub note: String,
    /// The recipe it is made from, and how many variants of it (each another seed); or the
    /// recordings it is (each a variant). One variant is drawn at random each time it plays (never
    /// the same twice running).
    #[serde(default)]
    pub recipe: String,
    #[serde(default = "one_u32")]
    pub variants: u32,
    #[serde(default)]
    pub recordings: Vec<String>,
    pub bus: String,
    #[serde(default = "one")]
    pub volume: f32,
    /// Each play's pitch, drawn from this range (multipliers), and how much quieter it may be
    /// drawn (a share of its volume).
    #[serde(default = "unit_range")]
    pub pitch: [f32; 2],
    #[serde(default)]
    pub vary: f32,
    /// Loops until it is let go (its recipe must be made to loop; a recording loops as it is).
    #[serde(default, rename = "loop")]
    pub looping: bool,
    /// Placed in space (else heard the same anywhere: the interface, beds of ambience).
    #[serde(default = "yes")]
    pub spatial: bool,
    /// Full volume within `near` metres, nothing beyond `far`, falling between as `rolloff` says.
    #[serde(default = "default_near")]
    pub near: f32,
    #[serde(default = "default_far")]
    pub far: f32,
    #[serde(default)]
    pub rolloff: Rolloff,
    /// How wide it is (metres): within that it surrounds you.
    #[serde(default)]
    pub size: f32,
    /// How much motion bends its pitch, and air dulls it with distance (1: as physics has it).
    #[serde(default = "one")]
    pub doppler: f32,
    #[serde(default = "one")]
    pub air: f32,
    /// Heard late, as sound travels (343 m/s).
    #[serde(default = "yes")]
    pub travels: bool,
    /// What it is worth when voices are short: a higher priority is mixed before any lower one
    /// however loud; within a priority, the louder as heard first.
    #[serde(default = "default_priority")]
    pub priority: u8,
    /// How many may play at once (0: any number; a louder new one takes the quietest's place),
    /// and how soon (seconds) after one starts another may.
    #[serde(default)]
    pub max: u32,
    #[serde(default)]
    pub cooldown: f32,
    /// The buses it turns down while it rings.
    #[serde(default)]
    pub duck: Option<DuckDef>,
    /// Seconds into its samples where its main transient lands (what
    /// [`Audio::play_event_toward`](crate::Audio::play_event_toward) aims at a moment).
    #[serde(default)]
    pub peak: f32,
    /// How much of it goes to the reverb (1: as distance has it).
    #[serde(default = "one")]
    pub reverb: f32,
}

impl SoundDef {
    pub fn shape(&self) -> Shape {
        Shape {
            near: self.near,
            far: self.far,
            rolloff: self.rolloff,
            size: self.size,
            doppler: self.doppler,
            air: self.air,
        }
    }
}

/// A sound as the bank keeps it.
#[derive(Clone, Debug)]
pub struct Sound {
    pub name: String,
    pub def: SoundDef,
    pub bus: u32,
    /// Its variants' samples.
    pub samples: Vec<u32>,
    pub shape: Shape,
    pub duck: Option<Duck>,
}

/// A sample to make: a recipe's variant, or a recording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SampleSpec {
    Recipe { recipe: String, seed: u64 },
    Recording(String),
}

/// One sample being prepared for the mixer: a recipe rendered, or a recording decoded, either
/// in bounded steps so the game can spread the work over frames.
pub enum Preparation {
    Recording(flac::Decoding, Recorded),
    Recipe(synth::Render),
}

impl Preparation {
    /// A recording's FLAC file, to decode into what the bank knows it as (`recorded`).
    pub fn recording(bytes: Vec<u8>, recorded: Recorded) -> Result<Preparation, String> {
        Ok(Preparation::Recording(flac::Decoding::new(bytes)?, recorded))
    }

    /// About `frames` more frames made; whether it is done.
    pub fn step(&mut self, frames: usize) -> bool {
        match self {
            Self::Recording(decoding, _) => decoding.step(frames),
            Self::Recipe(render) => render.step(frames),
        }
    }

    /// The sample (a recipe made nothing: none). A recording that decodes to other than the
    /// library knows it as is an error.
    pub fn finish(self) -> Result<Option<Pcm>, String> {
        match self {
            Self::Recording(decoding, recorded) => {
                let pcm = decoding.finish()?;
                if pcm.recorded() != recorded {
                    return Err(format!("decoded as {:?}, known as {recorded:?}", pcm.recorded()));
                }
                Ok(Some(pcm))
            }
            Self::Recipe(render) => Ok(render.finish()),
        }
    }
}

impl SampleSpec {
    /// The recipe's or the recording's name.
    pub fn name(&self) -> &str {
        match self {
            SampleSpec::Recipe { recipe, .. } => recipe,
            SampleSpec::Recording(name) => name,
        }
    }
}

/// A library, checked and indexed.
#[derive(Clone, Debug)]
pub struct Bank {
    sounds: Vec<Sound>,
    by_name: BTreeMap<String, SoundId>,
    /// The sounds taken out ([`Bank::remove`]), by name: their ids, kept for them to come back to.
    retired: BTreeMap<String, SoundId>,
    buses: Vec<(String, BusDef)>,
    samples: Vec<SampleSpec>,
    recipes: BTreeMap<String, Recipe>,
    recordings: BTreeMap<String, Recorded>,
    /// Every event name the bank has had, by its number (kept when it is taken out, for it to
    /// come back to).
    keys: BTreeMap<String, EventId>,
    /// Each event by its number: its name, and the event (none while it is taken out).
    events: Vec<(String, Option<Event>)>,
    /// What chains of names came to ([`Bank::resolve`]), until an event is added or taken out.
    resolved: Kept,
    hearing: Hearing,
}

impl Event {
    fn new(def: EventDef, sound: impl Fn(&String) -> Option<SoundId>) -> Result<Event, String> {
        let one = |sound: Names| LayerDef {
            note: String::new(),
            sound,
            delay: 0.0,
            volume: 1.0,
            pitch: unit_pitch(),
            chance: 1.0,
            within: None,
            beyond: None,
            who: Who::All,
        };
        let defs = match def {
            EventDef::One(name) => vec![one(Names::One(name))],
            EventDef::Many(names) => vec![one(Names::Many(names))],
            EventDef::Layered(layered) => layered.layers,
        };
        let mut sounds: Vec<SoundId> = Vec::new();
        let mut layers = Vec::with_capacity(defs.len());
        for (i, d) in defs.into_iter().enumerate() {
            let fail = |why: String| Err(format!("layer {i}: {why}"));
            if d.sound.names().is_empty() {
                return fail("names no sound".into());
            }
            let mut ids = Vec::new();
            for n in d.sound.names() {
                let Some(id) = sound(n) else { return fail(format!("no sound `{n}`")) };
                ids.push(id);
                if !sounds.contains(&id) {
                    sounds.push(id);
                }
            }
            let pitch = d.pitch.range();
            if !(0.0..=10.0).contains(&d.delay) {
                return fail(format!("its delay {} is not within 0..10 s", d.delay));
            }
            if !(d.volume >= 0.0 && d.volume.is_finite()) {
                return fail("its volume must be 0 or more".into());
            }
            if !(pitch[0] > 0.0 && pitch[1] >= pitch[0] && pitch[1].is_finite()) {
                return fail("its pitch range must be positive and rising".into());
            }
            if !(0.0..=1.0).contains(&d.chance) {
                return fail("its chance is a share, 0 to 1".into());
            }
            for (what, range) in [("within", d.within), ("beyond", d.beyond)] {
                if let Some([a, b]) = range
                    && !(a >= 0.0 && b > a && b.is_finite())
                {
                    return fail(format!("`{what}` needs two rising distances from 0"));
                }
            }
            layers.push(Layer {
                sounds: ids,
                delay: d.delay,
                volume: d.volume,
                pitch,
                chance: d.chance,
                within: d.within,
                beyond: d.beyond,
                who: d.who,
            });
        }
        Ok(Event { layers, sounds })
    }
}

impl Library {
    /// Add `other`'s buses, sounds, recipes, events and recordings; a name both have is an error.
    pub fn merge(&mut self, other: Library) -> Result<(), String> {
        fn into<T>(what: &str, a: &mut BTreeMap<String, T>, b: BTreeMap<String, T>) -> Result<(), String> {
            for (name, value) in b {
                if a.insert(name.clone(), value).is_some() {
                    return Err(format!("{what} `{name}` is defined twice"));
                }
            }
            Ok(())
        }
        into("bus", &mut self.buses, other.buses)?;
        into("sound", &mut self.sounds, other.sounds)?;
        into("recipe", &mut self.recipes, other.recipes)?;
        into("event", &mut self.events, other.events)?;
        if other.hearing.is_some() {
            if self.hearing.is_some() {
                return Err("`hearing` is set twice".into());
            }
            self.hearing = other.hearing;
        }
        into("recording", &mut self.recordings, other.recordings)
    }
}

impl Bank {
    pub fn new(library: Library) -> Result<Bank, String> {
        let Library { buses, sounds, recipes, events, recordings, hearing, .. } = library;
        if buses.len() > BUSES {
            return Err(format!("{} buses: at most {BUSES}", buses.len()));
        }
        let mut bank = Bank {
            sounds: Vec::new(),
            by_name: BTreeMap::new(),
            retired: BTreeMap::new(),
            buses: buses.into_iter().collect(),
            samples: Vec::new(),
            recipes: BTreeMap::new(),
            recordings,
            keys: BTreeMap::new(),
            events: Vec::new(),
            resolved: Kept::default(),
            hearing: hearing.unwrap_or_default(),
        };
        bank.add(Library { sounds, recipes, events, ..Library::default() })?;
        Ok(bank)
    }

    /// `library`'s recipes, sounds and events added to the bank, checked as [`Bank::new`] checks
    /// them, against the buses and the recordings the bank was made with: a game that fetches its
    /// libraries' files as they are wanted adds each as it comes. What the bank had keeps its ids;
    /// a new sound or sample takes the next (a sound taken out before, [`Bank::remove`], its own
    /// again), so a mixer holding samples by id goes on as it was. Its buses must be none (a
    /// mixer's are set when it is made), and a name the bank has already is an error. Nothing is
    /// added unless all of it is.
    pub fn add(&mut self, library: Library) -> Result<(), String> {
        let Library { buses, sounds: defs, recipes, events: event_names, recordings, hearing, .. } = library;
        if let Some(bus) = buses.keys().next() {
            return Err(format!("bus `{bus}`: a bank's buses are set when it is made"));
        }
        if hearing.is_some() {
            return Err("`hearing`: a bank's hearing is set when it is made".into());
        }
        if let Some(name) = recordings.keys().next() {
            return Err(format!("recording `{name}`: a bank knows its recordings when it is made"));
        }
        for (name, recipe) in &recipes {
            if self.recipes.contains_key(name) {
                return Err(format!("recipe `{name}` is defined twice"));
            }
            recipe.check().map_err(|e| format!("recipe `{name}`: {e}"))?;
        }
        let recipe = |name: &str| recipes.get(name).or_else(|| self.recipes.get(name));
        let mut samples: Vec<SampleSpec> = Vec::new();
        let mut sounds: Vec<(SoundId, Sound)> = Vec::new();
        let mut by_name: BTreeMap<String, SoundId> = BTreeMap::new();
        let mut next = self.sounds.len() as u32;
        for (name, def) in defs {
            let fail = |why: String| Err(format!("sound `{name}`: {why}"));
            if self.by_name.contains_key(&name) {
                return fail("it is defined twice".into());
            }
            // Its shortest variant: `peak` must fall within every one of them.
            let shortest: f32;
            let specs: Vec<SampleSpec> = match (def.recipe.is_empty(), def.recordings.is_empty()) {
                (false, true) => {
                    let Some(recipe) = recipe(&def.recipe) else {
                        return fail(format!("no recipe `{}`", def.recipe));
                    };
                    if def.looping && !recipe.loops() {
                        return fail(format!("it loops, but recipe `{}` is not made to (`loop`)", def.recipe));
                    }
                    if !(1..=16).contains(&def.variants) {
                        return fail("variants must be 1 to 16".into());
                    }
                    shortest = recipe.length;
                    // Its own name too: two sounds made of one recipe do not sound alike.
                    let seed = |v: u32| fnv64(format!("{}/{name}", def.recipe).as_bytes()) ^ v as u64;
                    (0..def.variants)
                        .map(|v| SampleSpec::Recipe { recipe: def.recipe.clone(), seed: seed(v) })
                        .collect()
                }
                (true, false) => {
                    if let Some(missing) = def.recordings.iter().find(|r| !self.recordings.contains_key(*r)) {
                        return fail(format!("no recording `{missing}`"));
                    }
                    if def.recordings.len() > 16 {
                        return fail("at most 16 recordings".into());
                    }
                    shortest = def.recordings.iter().map(|r| self.recordings[r].seconds()).fold(f32::INFINITY, f32::min);
                    def.recordings.iter().map(|r| SampleSpec::Recording(r.clone())).collect()
                }
                _ => return fail("needs a recipe or recordings, not both".into()),
            };
            let Some(bus) = self.buses.iter().position(|(b, _)| *b == def.bus) else {
                return fail(format!("no bus `{}`", def.bus));
            };
            if !(def.near > 0.0 && def.far > def.near) {
                return fail("needs 0 < near < far".into());
            }
            if !(def.pitch[0] > 0.0 && def.pitch[1] >= def.pitch[0]) {
                return fail("its pitch range must be positive and rising".into());
            }
            if !(0.0..=1.0).contains(&def.vary) {
                return fail("`vary` is a share, 0 to 1".into());
            }
            if !(def.peak >= 0.0 && def.peak < shortest) {
                return fail(format!("its `peak` must be within every one of its samples (0 to {shortest} s)"));
            }
            let duck = match &def.duck {
                None => None,
                Some(d) => {
                    let mut depth = [0.0; BUSES];
                    for (bus, &amount) in &d.buses {
                        let Some(b) = self.buses.iter().position(|(n, _)| n == bus) else {
                            return fail(format!("it ducks bus `{bus}`, which there is none of"));
                        };
                        if !(0.0..=1.0).contains(&amount) {
                            return fail(format!("it ducks `{bus}` by {amount}: a share, 0 to 1"));
                        }
                        depth[b] = amount;
                    }
                    let seconds = [d.attack, d.hold, d.release];
                    if seconds.iter().any(|s| !(0.0..=10.0).contains(s)) || d.release <= 0.0 {
                        return fail("its duck's attack and hold are 0 to 10 s, its release above 0".into());
                    }
                    Some(Duck { depth, attack: d.attack, hold: d.hold, release: d.release })
                }
            };
            let ids = specs
                .into_iter()
                .map(|spec| {
                    let had = self.samples.iter().position(|s| *s == spec);
                    let at = had.unwrap_or_else(|| {
                        let new = samples.iter().position(|s| *s == spec).unwrap_or_else(|| {
                            samples.push(spec);
                            samples.len() - 1
                        });
                        self.samples.len() + new
                    });
                    at as u32
                })
                .collect();
            let id = match self.retired.get(&name) {
                Some(&id) => id,
                None => {
                    next += 1;
                    SoundId(next - 1)
                }
            };
            by_name.insert(name.clone(), id);
            sounds.push((id, Sound { shape: def.shape(), name, bus: bus as u32, samples: ids, def, duck }));
        }
        let mut events = Vec::with_capacity(event_names.len());
        let named = |n: &String| by_name.get(n).or_else(|| self.by_name.get(n)).copied();
        for (key, def) in event_names {
            if self.key(&key).is_some() {
                return Err(format!("event `{key}` is defined twice"));
            }
            let event = Event::new(def, named).map_err(|why| format!("event `{key}`: {why}"))?;
            events.push((key, event));
        }
        // All of it checked: added.
        self.recipes.extend(recipes);
        self.samples.extend(samples);
        for (id, sound) in sounds {
            self.retired.remove(&sound.name);
            match self.sounds.get_mut(id.0 as usize) {
                Some(slot) => *slot = sound,
                None => self.sounds.push(sound),
            }
        }
        self.by_name.extend(by_name);
        for (key, event) in events {
            let next = EventId(self.events.len() as u32);
            let id = *self.keys.entry(key.clone()).or_insert(next);
            match self.events.get_mut(id.0 as usize) {
                Some(slot) => slot.1 = Some(event),
                None => self.events.push((key, Some(event))),
            }
        }
        self.resolved.forget();
        Ok(())
    }

    /// The events, sounds and recipes `library` defines taken out of the bank (the file a game added
    /// them from, let go): no event or name finds them from now on. Their ids are kept for them alone
    /// (added again, [`Bank::add`], each comes back to its own), so a voice still playing one plays
    /// out; their samples stay known (what the mixer holds of them is the game's to let go).
    pub fn remove(&mut self, library: &Library) {
        for name in library.recipes.keys() {
            self.recipes.remove(name);
        }
        for key in library.events.keys() {
            if let Some(&id) = self.keys.get(key) {
                self.events[id.0 as usize].1 = None;
            }
        }
        for name in library.sounds.keys() {
            if let Some(id) = self.by_name.remove(name) {
                self.retired.insert(name.clone(), id);
            }
        }
        self.resolved.forget();
    }

    /// A sound by name.
    pub fn sound(&self, name: &str) -> Option<SoundId> {
        self.by_name.get(name).copied()
    }

    /// The event named `key`, if the data names it now (an event of no layers too).
    pub fn key(&self, key: &str) -> Option<EventId> {
        self.keys.get(key).copied().filter(|id| self.events[id.0 as usize].1.is_some())
    }

    /// What `chain` comes to (see [`crate::chain`]): the first of its names the data names (an
    /// event of no layers too: silent on purpose, it stops the chain), most particular first,
    /// unless a name before it is one the game waits for (`pending`: an event of a file of its
    /// own not added yet), and then [`Resolved::Pending`]. Worked out once, kept until an event is
    /// added or taken out: `pending` is asked only then, so what it says may change only as a
    /// file the game waits for is added or taken out.
    pub fn resolve(&self, chain: &Chain<'_>, pending: impl Fn(&str) -> bool) -> Resolved {
        self.resolved.of(chain, || {
            let mut name = String::new();
            for i in 0..chain.len() {
                chain.write(i, &mut name);
                if let Some(id) = self.key(&name) {
                    return Resolved::Named(id, i);
                }
                if pending(&name) {
                    return Resolved::Pending;
                }
            }
            Resolved::Unnamed
        })
    }

    /// The event `key` names, if the bank has it now.
    fn event_of(&self, key: impl EventKey) -> Option<&Event> {
        self.events[key.id(self)?.0 as usize].1.as_ref()
    }

    /// The name of event `id` (one taken out too).
    pub fn name(&self, id: EventId) -> &str {
        &self.events[id.0 as usize].0
    }

    /// Every sound event `key` may make, each once, in the order its layers name them (none if
    /// the data names none).
    pub fn event(&self, key: impl EventKey) -> &[SoundId] {
        self.event_of(key).map_or(&[], |e| e.sounds.as_slice())
    }

    /// Whether the data names event `key`, even as one silent on purpose (no layers).
    pub fn names(&self, key: impl EventKey) -> bool {
        key.id(self).is_some()
    }

    /// Event `key`'s layers (one for an event naming a sound or several).
    pub fn layers(&self, key: impl EventKey) -> &[Layer] {
        self.event_of(key).map_or(&[], |e| e.layers.as_slice())
    }

    pub fn get(&self, id: SoundId) -> &Sound {
        &self.sounds[id.0 as usize]
    }

    pub fn sounds(&self) -> &[Sound] {
        &self.sounds
    }

    /// How walls and the ways round them take sound away.
    pub fn hearing(&self) -> &Hearing {
        &self.hearing
    }

    /// The buses, in their mixer order.
    pub fn buses(&self) -> &[(String, BusDef)] {
        &self.buses
    }

    pub fn bus(&self, name: &str) -> Option<u32> {
        self.buses.iter().position(|(b, _)| b == name).map(|b| b as u32)
    }

    /// Every sample the sounds need, by id.
    pub fn samples(&self) -> &[SampleSpec] {
        &self.samples
    }

    /// Make sample `id` at `rate`, if it is a recipe's (a recording's samples are the game's:
    /// [`Bank::recording`]).
    pub fn render(&self, id: u32, rate: f32) -> Option<Pcm> {
        match self.samples.get(id as usize)? {
            SampleSpec::Recipe { recipe, seed } => Some(synth::render(self.recipes.get(recipe)?, *seed, rate)),
            SampleSpec::Recording(_) => None,
        }
    }

    /// Prepare sample `id` for a mixer, if it is a recipe's (rendered incrementally); a
    /// recording is prepared from its file ([`Preparation::recording`], with [`Bank::recording`]).
    pub fn prepare(&self, id: u32, rate: f32) -> Option<Preparation> {
        match self.samples.get(id as usize)? {
            SampleSpec::Recipe { recipe, seed } => {
                Some(Preparation::Recipe(synth::Render::new(self.recipes.get(recipe)?.clone(), *seed, rate)))
            }
            SampleSpec::Recording(_) => None,
        }
    }

    /// Sample `id`'s recording, by name and as the library knows it, if it is one.
    pub fn recording(&self, id: u32) -> Option<(&str, Recorded)> {
        match self.samples.get(id as usize)? {
            SampleSpec::Recording(name) => Some((name, *self.recordings.get(name)?)),
            SampleSpec::Recipe { .. } => None,
        }
    }

    /// The event keys the data names, in order.
    pub fn events(&self) -> impl Iterator<Item = &str> {
        self.keys.iter().filter(|(_, id)| self.events[id.0 as usize].1.is_some()).map(|(name, _)| name.as_str())
    }
}
