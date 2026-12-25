//! The director: the game's side of audio (see the crate docs). Each frame the game says who
//! hears ([`Audio::listen`]), starts one-shots ([`Audio::play`]), names the loops that should be
//! sounding ([`Audio::hold`]), and calls [`Audio::update`], which works out what the mixer should
//! do and writes it as commands ([`Audio::take_commands`]) for the audio thread.
//!
//! **Samples** are the program's to make and load into the mixer, telling the director
//! ([`Audio::loaded`]); a sound none of whose samples is loaded is silent, and those it lacked are
//! reported ([`Audio::take_missing`]) for the program to make. One let go ([`Audio::unload`]) is
//! no longer loaded: its voices fade out, the mixer drops it, and it is reported missing again
//! when a sound needs it.
//!
//! **Voices** are everything playing, mixed or not. Every frame each is heard where it is
//! ([`spatial::hear`]), its loudness as heard times its volume and its bus's; those under
//! [`Settings::threshold`] are inaudible. The audible are ranked (priority first, then
//! loudness) and the first [`Settings::voices`] are mixed; any other is *virtual*: followed
//! silently, its place in its sound advancing, given back to the mixer (fading in where it would
//! be) when it ranks again. A one-shot that was virtual through most of its attack is dropped
//! rather than heard from its middle, unless what is left of it is long (an explosion's tail).
//!
//! **Events** ([`Audio::play_event`]) start every layer the data gives them
//! ([`Layer`](crate::bank::Layer)): each its own sound, after its own delay, at its own volume
//! and pitch, if its chance is drawn, as loud as its `within` and `beyond` say at the listener's
//! distance from the emit when the event starts, and only if the emit involves the listener
//! ([`Emit::mine`]) as its `who` asks; one of no layers is silent on purpose. [`Audio::play_event_toward`] aims a moment that is still to
//! come: each layer is placed so that its sound's `peak` lands its delay after that moment (a
//! swing heard to meet the blow, a breath drawn in to end on the blast); when that would have
//! been already, it starts that far into its sound. Its wait running out within a frame starts
//! it as far into its sound as the frame ran past, so its peak lands on time; any other wait
//! (a layer's delay, travel) keeps its attack and starts in the frame it falls due, up to a frame
//! late.
//! An event is named by its number in the bank, its name, or what a chain of names came to
//! ([`Bank::resolve`](crate::Bank::resolve)). [`Audio::play_event_within`] plays one that cannot
//! start yet (its samples not loaded, its cooldown holding it) as soon as it can within a while,
//! tried again each [`Audio::update`] (at most [`WITHIN`] waiting at once).
//!
//! **Starting** a sound draws a variant (never the one before), a pitch and a volume from its
//! data. Its `cooldown` refuses a start too soon after the last; its `max` refuses one more
//! than that many at once, unless the new one would be louder than the quietest playing, whose
//! place it takes. The same sound started twice in one frame within [`MERGE`] metres is one
//! sound, a little louder (a volley of arrows striking together). A sound placed in space that
//! `travels` waits to be heard as long as sound takes to cross the distance. At the tracked-voice
//! limit, a more important audible sound replaces the least important voice, including an
//! inaudible loop. A new request starts at its attack, independent of the preceding frame's time.
//!
//! **Loops** are held: the game names each by a key every frame it should sound (a fire, a
//! projectile's whistle, the wind about you), where it is now; one not named in a frame is let go
//! and fades out over [`Settings::release`].
//!
//! **The way to each voice** ([`Way`]: straight, through walls, past an edge, round corners) is
//! worked out over what the game knows ([`Surroundings`]: a straight line's walls, rays, the
//! openings it knows; [`crate::ways`]). [`Audio::update`] asks about at most
//! [`Settings::occlusion_per_frame`] voices a frame, new voices first, then by priority and
//! loudness: each one's straight line, then, with what is left of [`Settings::occlusion_lines`],
//! a way round for those behind something that are worth it (as loud as [`Settings::worth`] in
//! the open). New spatial voices wait silently for their first answer, which is heard at once
//! (and a sound that travels waits as much longer as its way is); later answers are due after
//! [`Settings::occlusion_every`] seconds, and every voice eases towards its new way (how muffled,
//! how long, where it seems to come from) over [`Settings::occlusion_glide`], so passing a corner
//! never jumps. While a voice worth it is behind something no way round was found for, the space
//! is not open and the listener is in no room a plan knows, a ring of rays round the listener
//! looks for openings ([`Settings::ring_rays`] a frame). The space around the listener is probed
//! ([`Probe`], [`Settings::probe_rays`] a frame) and becomes the reverb.
//!
//! **The world's time** ([`Audio::set_pace`]) plays everything on a bus in the world at its
//! pace: slowed time is lower and slower. The world's filter ([`Audio::set_world`]) and the
//! space's reverb (the probe's) are passed on as they change; a [`Muffle`]
//! ([`Audio::muffle`]) closes the world's filter for a moment and lets it open again (a blast
//! close by: shell shock). Several at once: the most closed and the quietest win, over what
//! `set_world` says.
//!
//! **Ducking.** A sound with a `duck` turns the buses it names down from the moment it is first
//! heard (after its travel), by their depth times how loud it is heard, rising over its attack,
//! held, recovering over its release. Several at once: on each bus the deepest wins.

use integra_math::random::Rng;
use integra_math::vec;

use crate::bank::{Bank, Duck, EventId, EventKey, SoundId};
use crate::command::{self, Commands, Params};
use crate::mixer;
use crate::probe::{Probe, Space};
use crate::spatial::{self, Heard, Listener, OPEN, SPEED_OF_SOUND};
use crate::ways::{self, Hearing, Surroundings, Way, Ways};

/// How open the space must be (the probe's [`Probe::open`]) for no ring to be cast round the
/// listener: out in the open, what stands in the way has its edges in the open too.
pub const OPEN_SPACE: f32 = 0.7;

/// The sounds no way round was found for that the ring's edges are ranked towards, at most.
const LOST: usize = 4;

/// Metres within which two starts of the same sound in one frame are one sound.
pub const MERGE: f32 = 1.5;
/// The master volume's share the mix is played at: room for a few loud sounds close by to sum
/// before the limiter has to turn them down.
pub const HEADROOM: f32 = 0.8;

/// The most events kept trying to start at once ([`Audio::play_event_within`]): past it, one that
/// cannot start now is dropped.
pub const WITHIN: usize = 64;

/// How the director spends the mixer.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Voices mixed at once at most (at most [`mixer::VOICES`]).
    pub voices: usize,
    /// Voices followed at once at most, mixed or not: a more important start replaces the least
    /// important voice; a start that cannot improve the selection is refused.
    pub most: usize,
    /// Loudness (a gain) below which a voice is not mixed (0.002 is -54 dB).
    pub threshold: f32,
    /// Seconds between asks about one voice's way, and voices asked a frame at most.
    pub occlusion_every: f32,
    pub occlusion_per_frame: usize,
    /// Line tests a frame at most: each voice asked takes one (its straight line), what is left
    /// finds ways round for those behind something.
    pub occlusion_lines: usize,
    /// How loud a voice behind something must be heard in the open (a gain, as `threshold`) to
    /// be worth a way round.
    pub worth: f32,
    /// Seconds a voice takes to ease most of the way to a new way.
    pub occlusion_glide: f32,
    /// Rays a frame cast round the listener for openings no plan knows (while one is wanted),
    /// and rays of the space's probe.
    pub ring_rays: usize,
    pub probe_rays: usize,
    /// Seconds a voice taken off the mixer fades out over; a held loop let go, and a voice
    /// given back to the mixer fades in over.
    pub fade: f32,
    pub release: f32,
    pub fade_in: f32,
}

impl Settings {
    /// [`Settings::voices`] by default.
    pub const DEFAULT_VOICES: usize = 40;
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            voices: Settings::DEFAULT_VOICES,
            most: 256,
            threshold: 0.002,
            occlusion_every: 0.15,
            occlusion_per_frame: 6,
            occlusion_lines: 24,
            worth: 0.02,
            occlusion_glide: 0.12,
            ring_rays: 4,
            probe_rays: 2,
            fade: 0.04,
            release: 0.3,
            fade_in: 0.06,
        }
    }
}

/// Where and how a sound is emitted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emit {
    /// Where it is (none: heard the same anywhere).
    pub at: Option<[f32; 3]>,
    pub velocity: [f32; 3],
    /// Times the sound's own volume and pitch.
    pub volume: f32,
    pub pitch: f32,
    /// The listener is involved (struck, or striking): layers that are only for them, or only
    /// for everyone else, are chosen by it.
    pub mine: bool,
}

impl Emit {
    /// At a point in the world.
    pub fn at(position: [f32; 3]) -> Emit {
        Emit { at: Some(position), velocity: [0.0; 3], volume: 1.0, pitch: 1.0, mine: false }
    }

    /// Heard the same anywhere.
    pub fn flat() -> Emit {
        Emit { at: None, velocity: [0.0; 3], volume: 1.0, pitch: 1.0, mine: false }
    }

    /// The listener is involved (see [`Emit::mine`](Emit#structfield.mine)).
    pub fn mine(mut self) -> Emit {
        self.mine = true;
        self
    }

    pub fn volume(mut self, volume: f32) -> Emit {
        self.volume = volume;
        self
    }

    pub fn pitch(mut self, pitch: f32) -> Emit {
        self.pitch = pitch;
        self
    }

    pub fn moving(mut self, velocity: [f32; 3]) -> Emit {
        self.velocity = velocity;
        self
    }
}

/// The world's filter closing for a moment: its cutoff falls towards `cutoff_hz` and its gain
/// towards `gain` over `attack` seconds, held for `hold`, and open again over `release`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Muffle {
    pub cutoff_hz: f32,
    pub gain: f32,
    pub attack: f32,
    pub hold: f32,
    pub release: f32,
}

impl Muffle {
    fn length(&self) -> f32 {
        self.attack + self.hold + self.release
    }

    /// Its cutoff and gain `t` seconds in.
    fn at(&self, t: f32) -> (f32, f32) {
        let e = crate::swell(t, self.attack, self.hold, self.release);
        (OPEN * (self.cutoff_hz / OPEN).powf(e), 1.0 + (self.gain - 1.0) * e)
    }
}

/// Duckers and muffles ringing at once, at most (a new one takes the oldest's place).
const DUCKERS: usize = 16;
const MUFFLES: usize = 8;

/// A duck ringing: how loud its sound was heard, and how long since.
#[derive(Clone, Copy, Debug)]
struct Ducker {
    duck: Duck,
    scale: f32,
    age: f32,
}

/// Where a start's sound begins: after a delay (seconds) from its start, or placed so its `peak`
/// lands that many seconds from now.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Begin {
    After(f32),
    PeakAt(f32),
}

/// What the director is doing, for a stats panel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// Voices mixed, followed silently, and waiting for travel or their first occlusion check.
    pub mixed: usize,
    pub silent: usize,
    pub waiting: usize,
    /// Command words the last update wrote.
    pub words: usize,
    /// Starts refused (cooldown, `max`, too many voices) and merged, since the session began.
    pub refused: u64,
    pub merged: u64,
    /// Voices replaced by a more valuable request, since the session began.
    pub stolen: u64,
    /// Voices asked about their way, line tests made, rays cast (the probe's and the ring's) and
    /// openings asked for, in the last update.
    pub asked: usize,
    pub lines: usize,
    pub rays: usize,
    pub gathers: usize,
}

/// How a start went.
enum Start {
    Voice(usize),
    Merged,
    No,
}

#[derive(Clone, Copy, Debug)]
enum Slot {
    Free,
    Busy,
    /// Fading out in the mixer until this time.
    Releasing(f64),
}

#[derive(Clone, Debug)]
struct Voice {
    sound: SoundId,
    sample: u32,
    key: Option<u64>,
    emit: Emit,
    volume: f32,
    /// The sound's volume and the variation drawn at start, preserved when held.
    volume_scale: f32,
    /// The variation drawn at start; the emitter's pitch remains adjustable.
    pitch: f32,
    looping: bool,
    /// Its sample's length and rate.
    frames: f64,
    sample_rate: f32,
    /// Frames of its sample played (mixed or not), and where in it it started.
    played: f64,
    offset: f64,
    /// Started at once from its start (one that may merge with a twin).
    plain: bool,
    /// Its duck has begun.
    ducked: bool,
    /// Seconds until it is heard (sound on its way).
    wait: f32,
    /// Placed so its peak lands at a moment ([`Begin::PeakAt`]): a wait running out within a
    /// frame starts it that far into its sound.
    aimed: bool,
    slot: Option<usize>,
    /// Its way as heard now, eased towards the last answer (`aim`); worth a way round, but none
    /// was found; heard again this frame.
    way: Way,
    aim: Way,
    lost: bool,
    rehear: bool,
    due: f64,
    /// The frame a held loop was last named in.
    held: u64,
    /// The frame it was requested in (it has not played during that frame's elapsed time).
    born: u64,
    heard: Heard,
    audible: f32,
    sent: Params,
    /// A held one-shot that has played out: kept (silent) while it is held, so it does not
    /// start again.
    spent: bool,
}

/// The director.
pub struct Audio {
    bank: Bank,
    settings: Settings,
    rate: f32,
    listener: Listener,
    voices: Vec<Option<Voice>>,
    free: Vec<usize>,
    slots: Vec<Slot>,
    /// Each sample's length (frames) and rate, once the mixer has it.
    loaded: Vec<Option<(f64, f32)>>,
    /// The samples a sound asked to start needed and the mixer does not have yet, since
    /// [`Audio::take_missing`] last took them.
    missing: std::collections::BTreeSet<u32>,
    /// Samples let go ([`Audio::unload`]) since the commands were last taken: told to the mixer as
    /// they are taken, after anything loaded meanwhile.
    unloads: Vec<u32>,
    /// Each sound's last start (clock) and variant.
    last: Vec<(f64, u32)>,
    out: Commands,
    taken: Vec<u32>,
    clock: f64,
    frame: u64,
    dice: Rng,
    /// The player's volume for each bus, and what was last sent for each.
    volumes: Vec<f32>,
    sent_buses: Vec<f32>,
    master: f32,
    sent_master: f32,
    duckers: Vec<Ducker>,
    ducks: [f32; mixer::BUSES],
    muffles: Vec<(Muffle, f32)>,
    muffled: bool,
    pace: f32,
    world: (f32, f32),
    sent_world: (f32, f32),
    space: Space,
    sent_space: Option<Space>,
    probe: Probe,
    ways: Ways,
    hearing: Hearing,
    /// This frame's voices behind something: each, where its way is found from
    /// ([`Surroundings::source`]), what stands in its line, whether it is new, and the way it was
    /// last told.
    behind: Vec<(usize, [f32; 3], f32, bool, Way)>,
    stats: Stats,
    order: Vec<usize>,
    asks: Vec<usize>,
    keep: Vec<bool>,
    /// Events that could not start yet ([`Audio::play_event_within`]): each as it was emitted, and
    /// the seconds it may still start in.
    within: Vec<(EventId, Emit, f32)>,
}

impl Audio {
    /// A director for `bank`'s sounds, for a mixer rendering at `rate`.
    pub fn new(bank: Bank, rate: f32, settings: Settings) -> Audio {
        let buses = bank.buses().len();
        let sounds = bank.sounds().len();
        let samples = bank.samples().len();
        let settings = Settings { voices: settings.voices.clamp(1, mixer::VOICES), ..settings };
        let hearing = *bank.hearing();
        Audio {
            bank,
            settings,
            rate,
            listener: Listener::default(),
            voices: Vec::with_capacity(settings.most),
            free: Vec::with_capacity(settings.most),
            // Every mixer voice: those fading out do not count against `voices`.
            slots: vec![Slot::Free; mixer::VOICES],
            loaded: vec![None; samples],
            missing: std::collections::BTreeSet::new(),
            unloads: Vec::new(),
            last: vec![(f64::NEG_INFINITY, u32::MAX); sounds],
            out: Commands::default(),
            taken: Vec::new(),
            clock: 0.0,
            frame: 1,
            dice: Rng::seeded(0x5EED),
            volumes: vec![1.0; buses],
            sent_buses: vec![f32::NAN; buses],
            master: 1.0,
            sent_master: f32::NAN,
            duckers: Vec::with_capacity(DUCKERS),
            ducks: [0.0; mixer::BUSES],
            muffles: Vec::with_capacity(MUFFLES),
            muffled: false,
            pace: 1.0,
            world: (OPEN, 1.0),
            sent_world: (f32::NAN, f32::NAN),
            space: Space::OPEN,
            sent_space: None,
            probe: Probe::default(),
            ways: Ways::default(),
            hearing,
            behind: Vec::with_capacity(settings.occlusion_per_frame),
            stats: Stats::default(),
            order: Vec::with_capacity(settings.most),
            asks: Vec::with_capacity(settings.most),
            keep: Vec::with_capacity(settings.most),
            within: Vec::new(),
        }
    }

    pub fn bank(&self) -> &Bank {
        &self.bank
    }

    /// `library`'s sounds and events added to the bank ([`Bank::add`]: a file of the game's
    /// libraries come): what it adds plays once its samples are loaded, and nothing playing is
    /// touched.
    pub fn add(&mut self, library: crate::bank::Library) -> Result<(), String> {
        self.bank.add(library)?;
        self.loaded.resize(self.bank.samples().len(), None);
        self.last.resize(self.bank.sounds().len(), (f64::NEG_INFINITY, u32::MAX));
        Ok(())
    }

    /// The events and sounds `library` defines taken out of the bank ([`Bank::remove`]: the file
    /// let go). A voice playing one of them plays out; its samples are the game's to let go
    /// ([`Audio::unload`]).
    pub fn remove(&mut self, library: &crate::bank::Library) {
        self.bank.remove(library);
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// A recipe's sample prepared for this director's mixer (a recording is prepared from its
    /// file: [`crate::bank::Preparation::recording`]).
    pub fn prepare_sample(&self, id: u32) -> Option<crate::bank::Preparation> {
        self.bank.prepare(id, self.rate)
    }

    /// The mixer has sample `id`, `frames` long at `rate`: sounds made of it may play. One let go
    /// since the commands were last taken ([`Audio::unload`]) is not let go after all: the mixer
    /// has the new one.
    pub fn loaded(&mut self, id: u32, frames: usize, rate: f32) {
        if let Some(slot) = self.loaded.get_mut(id as usize) {
            *slot = Some((frames as f64, rate));
            self.missing.remove(&id);
            self.unloads.retain(|&u| u != id);
        }
    }

    /// Let sample `id` go (it is not needed for a while, and its PCM is large): every voice playing
    /// it is let go, fading out over [`Settings::fade`], and the mixer drops it once they have
    /// ([`command::UNLOAD`], written as the commands are next taken, so a sample the program loads
    /// meanwhile is not dropped instead). From now on it is not loaded ([`Audio::has`] says so,
    /// [`Audio::ready`] too): a sound that needs it is reported missing ([`Audio::take_missing`])
    /// and the program makes it again ([`Audio::loaded`]). Nothing for a sample not loaded.
    pub fn unload(&mut self, id: u32) {
        let Some(slot) = self.loaded.get_mut(id as usize).filter(|slot| slot.is_some()) else { return };
        *slot = None;
        for i in 0..self.voices.len() {
            if self.voices[i].as_ref().is_some_and(|v| v.sample == id) {
                self.release(i, self.settings.fade);
            }
        }
        self.unloads.push(id);
    }

    /// Whether every sample is loaded.
    pub fn ready(&self) -> bool {
        self.loaded.iter().all(Option::is_some)
    }

    /// Whether the mixer has sample `id`.
    pub fn has(&self, id: u32) -> bool {
        self.loaded.get(id as usize).is_some_and(Option::is_some)
    }

    /// The samples sounds asked to start needed and the mixer did not have (and was not given
    /// since), each once, since this was last called: what a program loading its samples as they are
    /// needed makes next.
    pub fn take_missing(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.missing).into_iter().collect()
    }

    pub fn listen(&mut self, listener: Listener) {
        self.listener = listener;
    }

    pub fn listener(&self) -> &Listener {
        &self.listener
    }

    /// The player's volume for bus `name` (0..1, or more).
    pub fn set_volume(&mut self, bus: &str, volume: f32) {
        if let Some(b) = self.bank.bus(bus) {
            self.volumes[b as usize] = volume.max(0.0);
        }
    }

    /// Spend the mixer as `settings` say from now on (voices playing beyond the new cap are taken
    /// off the mixer at the next update, as any voice that loses its place is).
    pub fn set_settings(&mut self, settings: Settings) {
        let most = self.settings.most;
        self.settings = Settings { voices: settings.voices.clamp(1, mixer::VOICES), most, ..settings };
    }

    pub fn set_master(&mut self, volume: f32) {
        self.master = volume.max(0.0);
    }

    /// The world's time runs at `pace` (1: as normal): sounds in the world play at it.
    pub fn set_pace(&mut self, pace: f32) {
        self.pace = pace.clamp(0.05, 4.0);
    }

    /// The world's mix passes a low-pass at `cutoff` Hz, at `gain`.
    pub fn set_world(&mut self, cutoff: f32, gain: f32) {
        self.world = (cutoff.clamp(40.0, OPEN), gain.max(0.0));
    }

    /// Close the world's filter for a moment (see [`Muffle`]).
    pub fn muffle(&mut self, muffle: Muffle) {
        let sane = |s: f32| if s.is_finite() { s.clamp(0.0, 30.0) } else { 0.0 };
        let muffle = Muffle {
            cutoff_hz: if muffle.cutoff_hz.is_finite() { muffle.cutoff_hz.clamp(40.0, OPEN) } else { OPEN },
            gain: if muffle.gain.is_finite() { muffle.gain.clamp(0.0, 1.0) } else { 1.0 },
            attack: sane(muffle.attack),
            hold: sane(muffle.hold),
            release: sane(muffle.release),
        };
        if self.muffles.len() == MUFFLES {
            let oldest = (0..MUFFLES).max_by(|&a, &b| self.muffles[a].1.total_cmp(&self.muffles[b].1)).expect("full");
            self.muffles.swap_remove(oldest);
        }
        self.muffles.push((muffle, 0.0));
    }

    /// The space round the listener as its probe hears it (the reverb's), and how open it is.
    pub fn probe(&self) -> &Probe {
        &self.probe
    }

    /// What is known of the ways round: the openings near the listener, the edges its ring found.
    pub fn ways(&self) -> &Ways {
        &self.ways
    }

    /// Another place (a warp, another world): the space round the listener is probed afresh and
    /// the ways round looked for anew.
    pub fn relocate(&mut self) {
        self.probe.reset();
        self.ways.reset();
    }

    /// The way the loop held by `key` is heard now ([`Audio::hold`]), if it is followed.
    pub fn way(&self, key: u64) -> Option<Way> {
        self.voices.iter().flatten().find(|v| v.key == Some(key)).map(|v| v.way)
    }

    /// Start `sound` as `emit` says. Whether it will be heard (started, or merged into one
    /// that just started); not if it is refused (see the module docs) or not loaded yet.
    pub fn play(&mut self, sound: SoundId, emit: Emit) -> bool {
        !matches!(self.start(sound, emit, None, Begin::After(0.0)), Start::No)
    }

    /// Start event `key`'s layers now (see the module docs). Whether any will be heard.
    pub fn play_event(&mut self, key: impl EventKey, emit: Emit) -> bool {
        self.play_layers(key, emit, None)
    }

    /// Start event `key`'s layers now, or, if none could start (its samples not loaded yet, its
    /// sound's cooldown holding it after the one before), as soon as one can within `late`
    /// seconds ([`Audio::update`] tries again each frame); later, it is dropped. Whether any will
    /// be heard now.
    pub fn play_event_within(&mut self, key: impl EventKey, emit: Emit, late: f32) -> bool {
        let Some(id) = key.id(&self.bank) else { return false };
        let started = self.play_layers(id, emit, None);
        if !started && late > 0.0 && self.within.len() < WITHIN {
            self.within.push((id, emit, late));
        }
        started
    }

    /// Start event `key`'s layers aimed at a moment `seconds` from now: each sound's `peak`
    /// lands its layer's delay after it (see the module docs). Whether any will be heard.
    pub fn play_event_toward(&mut self, key: impl EventKey, emit: Emit, seconds: f32) -> bool {
        self.play_layers(key, emit, Some(if seconds.is_finite() { seconds.clamp(-10.0, 10.0) } else { 0.0 }))
    }

    /// How long before its moment event `key` must be started ([`Audio::play_event_toward`]) for
    /// every layer to be heard from its start, its `peak` landing on time: at the world's pace and
    /// the slowest pitch it may draw; seconds, 0 at least.
    pub fn lead(&self, key: impl EventKey) -> f32 {
        let mut lead = 0.0f32;
        for layer in self.bank.layers(key) {
            for &sound in &layer.sounds {
                let entry = self.bank.get(sound);
                let pace = if self.bank.buses()[entry.bus as usize].1.world { self.pace } else { 1.0 };
                let speed = (layer.pitch[0] * entry.def.pitch[0] * pace).max(1e-3);
                lead = lead.max(entry.def.peak / speed - layer.delay);
            }
        }
        lead
    }

    fn play_layers(&mut self, key: impl EventKey, emit: Emit, toward: Option<f32>) -> bool {
        let Some(key) = key.id(&self.bank) else { return false };
        let distance = emit.at.map_or(0.0, |at| vec::distance(at, self.listener.position));
        let mut heard = false;
        for l in 0..self.bank.layers(key).len() {
            let layer = &self.bank.layers(key)[l];
            if !layer.who.hears(emit.mine) || self.dice.unit() >= layer.chance {
                continue;
            }
            let reach = layer.reach(distance);
            if reach <= 0.0 {
                continue;
            }
            let sound = layer.sounds[self.dice.below(layer.sounds.len() as u32) as usize];
            let pitch = self.dice.range(layer.pitch[0], layer.pitch[1]);
            let emit = Emit { volume: emit.volume * layer.volume * reach, pitch: emit.pitch * pitch, ..emit };
            let begin = match toward {
                None => Begin::After(layer.delay),
                Some(seconds) => Begin::PeakAt(seconds + layer.delay),
            };
            heard |= !matches!(self.start(sound, emit, None, begin), Start::No);
        }
        heard
    }

    /// Keep the loop `key` sounding `sound` as `emit` says, this frame (see the module docs).
    pub fn hold(&mut self, key: u64, sound: SoundId, emit: Emit) {
        let found = self.voices.iter().position(|v| v.as_ref().is_some_and(|v| v.key == Some(key)));
        if let Some(i) = found {
            let v = self.voices[i].as_mut().expect("found");
            if v.sound == sound {
                v.emit = emit;
                v.volume = emit.volume * v.volume_scale;
                v.held = self.frame;
                return;
            }
            self.release(i, self.settings.fade);
        }
        if let Start::Voice(i) = self.start(sound, emit, Some(key), Begin::After(0.0)) {
            self.voices[i].as_mut().expect("started").held = self.frame;
        }
    }

    /// Hold the first sound event `event` names as the loop `key` (see [`Audio::hold`]); an event
    /// the bank does not name, or one of no layers, holds nothing.
    pub fn hold_event(&mut self, key: u64, event: impl EventKey, emit: Emit) {
        if let Some(&sound) = self.bank.event(event).first() {
            self.hold(key, sound, emit);
        }
    }

    /// Stop everything, fading out over `fade` seconds (another world, signing out).
    pub fn hush(&mut self, fade: f32) {
        self.voices.clear();
        self.free.clear();
        self.within.clear();
        self.slots.fill(Slot::Releasing(self.clock + fade as f64 + 0.05));
        self.out.hush(fade);
    }

    fn start(&mut self, sound: SoundId, emit: Emit, key: Option<u64>, begin: Begin) -> Start {
        let entry = self.bank.get(sound);
        let def = &entry.def;
        let (spatial, travels, cooldown, max) = (def.spatial, def.travels, def.cooldown, def.max);
        let (pitch_range, vary, looping, peak) = (def.pitch, def.vary, def.looping, def.peak);
        let world = self.bank.buses()[entry.bus as usize].1.world;
        let plain = begin == Begin::After(0.0);
        let volume = emit.volume * def.volume;
        let base_volume = def.volume;
        // Its variants the mixer has, never the last one twice running.
        let (last_at, last_variant) = self.last[sound.0 as usize];
        let ready = entry.samples.iter().filter(|&&sample| self.loaded[sample as usize].is_some()).count();
        if ready < entry.samples.len() {
            self.missing.extend(entry.samples.iter().filter(|&&sample| self.loaded[sample as usize].is_none()));
        }
        if ready == 0 {
            return Start::No;
        }
        let at = emit.at.filter(|_| spatial);
        // Started in the same place this frame: one sound, louder.
        if key.is_none()
            && plain
            && let Some(at) = at
        {
            let frame = self.frame;
            let twin = self.voices.iter_mut().flatten().find(|v| {
                v.sound == sound
                    && v.key.is_none()
                    && v.plain
                    && v.born == frame
                    && v.emit.at.is_some_and(|a| vec::distance(a, at) < MERGE)
            });
            if let Some(v) = twin {
                let loudest = v.volume.max(volume);
                v.volume = (loudest * 1.12).min(v.volume + volume);
                self.stats.merged += 1;
                return Start::Merged;
            }
        }
        if key.is_none() && cooldown > 0.0 && self.clock - last_at < cooldown as f64 {
            self.stats.refused += 1;
            return Start::No;
        }
        let importance = self.importance(sound, emit, volume);
        let mut victim = None;
        // At most `max` at once: a louder one takes the quietest's place.
        if max > 0 {
            let mut count = 0;
            let quietest = self
                .voices
                .iter()
                .enumerate()
                .filter_map(|(i, v)| {
                    let v = v.as_ref().filter(|v| v.sound == sound && !v.spent)?;
                    count += 1;
                    Some((i, self.importance(v.sound, v.emit, v.volume).1))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if count >= max as usize {
                let (i, loudness) = quietest.expect("max > 0");
                if importance.1 > loudness {
                    victim = Some(i);
                } else {
                    self.stats.refused += 1;
                    return Start::No;
                }
            }
        }
        if victim.is_none() && self.voices.len() - self.free.len() >= self.settings.most {
            let weakest = self
                .voices
                .iter()
                .enumerate()
                .filter_map(|(i, v)| {
                    let v = v.as_ref()?;
                    Some((i, if v.spent { (0, 0.0) } else { self.importance(v.sound, v.emit, v.volume) }))
                })
                .min_by(|a, b| compare_importance(a.1, b.1));
            if let Some((i, _)) = weakest.filter(|(_, value)| compare_importance(importance, *value).is_gt()) {
                victim = Some(i);
            } else {
                self.stats.refused += 1;
                return Start::No;
            }
        }
        let entry = self.bank.get(sound);
        let variants = || {
            entry.samples.iter().enumerate().filter(|&(variant, &sample)| {
                self.loaded[sample as usize].is_some() && (ready == 1 || variant as u32 != last_variant)
            })
        };
        let draw = self.dice.below(variants().count() as u32) as usize;
        let (variant, &sample) = variants().nth(draw).expect("ready");
        let (frames, sample_rate) = self.loaded[sample as usize].expect("ready");
        let pitch = self.dice.range(pitch_range[0], pitch_range[1]);
        let volume_scale = base_volume * (1.0 - vary * self.dice.unit());
        // How long it waits before it starts, and where in its sample it starts.
        let (lead, offset) = match begin {
            Begin::After(delay) => (delay.max(0.0), 0.0),
            Begin::PeakAt(moment) => {
                let speed = (emit.pitch * pitch * if world { self.pace } else { 1.0 }).max(1e-3);
                let lead = moment - peak / speed;
                if lead >= 0.0 { (lead, 0.0) } else { (0.0, -lead as f64 * (speed * sample_rate) as f64) }
            }
        };
        if !looping && offset >= frames {
            return Start::No;
        }
        if let Some(i) = victim {
            self.release(i, self.settings.fade);
            self.stats.stolen += 1;
        }
        let wait = lead
            + match at {
                Some(at) if travels => vec::distance(at, self.listener.position) / SPEED_OF_SOUND,
                _ => 0.0,
            };
        let voice = Voice {
            sound,
            sample,
            key,
            emit,
            volume: emit.volume * volume_scale,
            volume_scale,
            pitch,
            looping,
            frames,
            sample_rate,
            played: offset % frames.max(1.0),
            offset: offset % frames.max(1.0),
            plain,
            ducked: false,
            wait,
            aimed: matches!(begin, Begin::PeakAt(_)),
            slot: None,
            way: Way::OPEN,
            aim: Way::OPEN,
            lost: false,
            rehear: false,
            due: f64::NEG_INFINITY,
            held: self.frame,
            born: self.frame,
            heard: Heard::FLAT,
            audible: 0.0,
            sent: Params::default(),
            spent: false,
        };
        let i = match self.free.pop() {
            Some(i) => {
                self.voices[i] = Some(voice);
                i
            }
            None => {
                self.voices.push(Some(voice));
                self.voices.len() - 1
            }
        };
        self.last[sound.0 as usize] = (self.clock, variant as u32);
        Start::Voice(i)
    }

    /// Let voice `i` go, fading out over `fade`.
    fn release(&mut self, i: usize, fade: f32) {
        let Some(v) = self.voices[i].take() else { return };
        if let Some(s) = v.slot {
            self.out.stop(s as u32, fade);
            self.slots[s] = Slot::Releasing(self.clock + fade as f64 + 0.02);
        }
        self.free.push(i);
    }

    /// Retire voice `i` without a word to the mixer (it has played out there, or never started).
    fn retire(&mut self, i: usize, linger: f64) {
        let Some(v) = self.voices[i].as_mut() else { return };
        if let Some(s) = v.slot.take() {
            self.slots[s] = Slot::Releasing(self.clock + linger);
        }
        if v.key.is_some() {
            v.spent = true;
            v.audible = 0.0;
        } else {
            self.voices[i] = None;
            self.free.push(i);
        }
    }

    /// Bus `b`'s gain now: its own volume, the player's, and any ducking.
    fn bus_gain(&self, b: usize) -> f32 {
        let def = &self.bank.buses()[b].1;
        def.volume * self.volumes[b] * (1.0 - self.ducks[b].min(1.0))
    }

    /// Each bus's deepest duck now.
    fn duck_levels(&mut self) {
        self.ducks = [0.0; mixer::BUSES];
        for d in &self.duckers {
            let level = d.scale * crate::swell(d.age, d.duck.attack, d.duck.hold, d.duck.release);
            for (duck, depth) in self.ducks.iter_mut().zip(d.duck.depth) {
                *duck = duck.max(depth * level);
            }
        }
    }

    /// The world's filter now: what `set_world` says, closed further by any muffle.
    fn world_now(&self) -> (f32, f32) {
        let (mut cutoff, mut gain) = (OPEN, 1.0f32);
        for (m, age) in &self.muffles {
            let (c, g) = m.at(*age);
            cutoff = cutoff.min(c);
            gain = gain.min(g);
        }
        (self.world.0.min(cutoff), self.world.1 * gain)
    }

    fn hear(&self, v: &Voice) -> Heard {
        let entry = self.bank.get(v.sound);
        match v.emit.at {
            Some(at) if entry.def.spatial => spatial::hear(&self.listener, at, v.emit.velocity, &entry.shape, &v.way),
            _ => Heard::FLAT,
        }
    }

    /// Admission uses current positions, without spending an occlusion ray. Inaudible voices
    /// have no priority over an audible request, whatever their authored priority.
    fn importance(&self, sound: SoundId, emit: Emit, volume: f32) -> (u8, f32) {
        let entry = self.bank.get(sound);
        let heard = match emit.at.filter(|_| entry.def.spatial) {
            Some(at) => spatial::hear(&self.listener, at, emit.velocity, &entry.shape, &Way::OPEN),
            None => Heard::FLAT,
        };
        let audible = heard.loudness() * volume * self.bus_gain(entry.bus as usize);
        (if audible >= self.settings.threshold { entry.def.priority } else { 0 }, audible)
    }

    /// What voice `v` should play as now.
    fn params(&self, v: &Voice) -> Params {
        let entry = self.bank.get(v.sound);
        let world = self.bank.buses()[entry.bus as usize].1.world;
        let pace = if world { self.pace } else { 1.0 };
        let h = &v.heard;
        let send =
            if world { entry.def.reverb * h.attenuation.sqrt() * v.volume * (1.0 - 0.5 * v.way.muffle) } else { 0.0 };
        Params {
            rate: v.emit.pitch * v.pitch * h.pitch * pace * v.sample_rate / self.rate,
            gain: h.gain.map(|g| g * v.volume),
            delay: h.delay,
            cutoff: h.cutoff,
            highs: h.highs,
            send,
        }
    }

    /// One frame on, `dt` seconds after the last (see the module docs), in `world`: what stands
    /// between the listener and its sounds, and the openings round it.
    pub fn update(&mut self, dt: f32, world: &mut dyn Surroundings) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.25) } else { 0.0 };
        self.clock += dt as f64;
        self.ways.frame();
        // The space round the listener.
        let ear = self.listener.position;
        let rays = self.settings.probe_rays;
        self.space = self.probe.update(ear, dt, rays, &mut |at, direction, reach| world.ray(at, direction, reach));
        let probed = rays.min(crate::probe::FAN);
        // What could not start yet tries again (`play_event_within`), until it starts or is too late.
        let mut within = std::mem::take(&mut self.within);
        within.retain_mut(|(key, emit, late)| {
            *late -= dt;
            *late > 0.0 && !self.play_layers(*key, *emit, None)
        });
        self.within = within;
        for d in &mut self.duckers {
            d.age += dt;
        }
        self.duckers.retain(|d| d.age < d.duck.attack + d.duck.hold + d.duck.release);
        for (_, age) in &mut self.muffles {
            *age += dt;
        }
        self.muffles.retain(|(m, age)| *age < m.length());
        self.duck_levels();
        for s in &mut self.slots {
            if let Slot::Releasing(until) = *s
                && until <= self.clock
            {
                *s = Slot::Free;
            }
        }
        // Held loops not named this frame are let go.
        for i in 0..self.voices.len() {
            if self.voices[i].as_ref().is_some_and(|v| v.key.is_some() && v.held < self.frame) {
                self.release(i, self.settings.release);
            }
        }
        // Advance; retire what has played out.
        for i in 0..self.voices.len() {
            let Some(v) = self.voices[i].as_mut() else { continue };
            if v.spent || v.born == self.frame {
                continue;
            }
            // A new audible spatial voice keeps its attack while waiting for the ray budget.
            if v.due == f64::NEG_INFINITY
                && v.audible >= self.settings.threshold
                && v.emit.at.is_some()
                && self.bank.get(v.sound).def.spatial
            {
                continue;
            }
            // A wait that runs out within this frame's time ran out that far before its end: an
            // aimed voice starts that far into its sound, so its peak lands on time.
            let elapsed = if v.wait > 0.0 {
                v.wait -= dt;
                if v.wait > 0.0 {
                    continue;
                }
                let over = std::mem::replace(&mut v.wait, 0.0).abs();
                if v.aimed { over } else { 0.0 }
            } else {
                dt
            };
            let bus = self.bank.get(v.sound).bus as usize;
            let pace = if self.bank.buses()[bus].1.world { self.pace } else { 1.0 };
            v.played += elapsed as f64 * (v.sample_rate * v.emit.pitch * v.pitch * v.heard.pitch * pace) as f64;
            if v.looping {
                v.played %= v.frames.max(1.0);
            } else if v.played >= v.frames {
                // The mixer ends it by itself; its slot waits a moment in case it is a little behind.
                self.retire(i, 0.1);
            }
        }
        // Hear every voice, ask about the walls in front of the loudest due, hear them again.
        let gains: [f32; mixer::BUSES] =
            std::array::from_fn(|b| if b < self.bank.buses().len() { self.bus_gain(b) } else { 0.0 });
        let live = |v: &Voice| v.wait <= 0.0 && !v.spent;
        for i in 0..self.voices.len() {
            let Some(v) = self.voices[i].as_ref().filter(|v| live(v)) else { continue };
            let heard = self.hear(v);
            let audible = heard.loudness() * v.volume * gains[self.bank.get(v.sound).bus as usize];
            let v = self.voices[i].as_mut().expect("live");
            (v.heard, v.audible) = (heard, audible);
        }
        let threshold = self.settings.threshold;
        let mut asks = std::mem::take(&mut self.asks);
        asks.clear();
        asks.extend((0..self.voices.len()).filter_map(|i| {
            let v = self.voices[i].as_ref().filter(|v| live(v))?;
            let placed = v.emit.at.is_some() && self.bank.get(v.sound).def.spatial;
            (placed && v.audible >= threshold && v.due <= self.clock).then_some(i)
        }));
        // First checks precede refreshes. Within each group, protect important sounds first.
        asks.sort_unstable_by(|&a, &b| {
            let (a, b) = (self.voices[a].as_ref().unwrap(), self.voices[b].as_ref().unwrap());
            (b.due == f64::NEG_INFINITY)
                .cmp(&(a.due == f64::NEG_INFINITY))
                .then(self.bank.get(b.sound).def.priority.cmp(&self.bank.get(a.sound).def.priority))
                .then(b.audible.total_cmp(&a.audible))
        });
        let asked = asks.len().min(self.settings.occlusion_per_frame);
        // Each voice asked: its straight line.
        let hearing = self.hearing;
        let mut lines = self.settings.occlusion_lines.max(asked);
        let mut behind = std::mem::take(&mut self.behind);
        behind.clear();
        for &i in &asks[..asked] {
            let v = self.voices[i].as_mut().expect("asked");
            let at = world.source(v.emit.at.expect("placed"));
            let answer = world.line(ear, at);
            let blocked = if answer.is_finite() { answer.clamp(0.0, 1.0) } else { 0.0 };
            let first = v.due == f64::NEG_INFINITY;
            let before = v.aim;
            v.aim = if blocked > 0.0 { Way::through(blocked * hearing.wall) } else { Way::OPEN };
            v.lost = false;
            if first {
                v.way = v.aim;
            }
            v.rehear = true;
            v.due = self.clock + self.settings.occlusion_every as f64;
            if blocked > 0.0 {
                behind.push((i, at, blocked, first, before));
            }
        }
        lines -= asked;
        self.ways.lines += asked;
        self.asks = asks;
        // Those behind something, worth it, the most important first: a way round.
        let worth = |audio: &Audio, v: &Voice| {
            let entry = audio.bank.get(v.sound);
            let at = v.emit.at.expect("placed");
            let open =
                spatial::attenuation(&entry.shape, vec::distance(at, ear)) * v.volume * gains[entry.bus as usize];
            open >= audio.settings.worth
        };
        if behind.iter().any(|&(i, ..)| worth(self, self.voices[i].as_ref().expect("asked"))) {
            self.ways.gather(world, ear, self.clock);
        }
        for &(i, at, blocked, first, before) in &behind {
            let v = self.voices[i].as_ref().expect("asked");
            if !worth(self, v) {
                continue;
            }
            if lines == 0 {
                // No lines left this frame: the way round it had stands, and it is asked again
                // next frame.
                let v = self.voices[i].as_mut().expect("asked");
                if before.via.is_some() {
                    v.aim = before;
                }
                if first {
                    v.way = v.aim;
                }
                v.due = self.clock;
                continue;
            }
            let travels = self.bank.get(v.sound).def.travels;
            let aim = self.ways.round(world, &hearing, ear, at, blocked, &before, &mut lines);
            let v = self.voices[i].as_mut().expect("asked");
            v.aim = aim;
            v.lost = aim.via.is_none();
            if first {
                v.way = aim;
                // Sound that travels takes as much longer as its way is.
                if travels && aim.longer > 0.0 {
                    v.wait = aim.longer / SPEED_OF_SOUND;
                }
            }
        }
        self.behind = behind;
        // A ring round the listener for openings no plan knows: while a voice worth it is behind
        // something no way was found round, out of the open and of any room a plan knows.
        let mut lost = [[0.0; 3]; LOST];
        let mut n = 0;
        for v in self.voices.iter().flatten().filter(|v| v.lost && live(v)) {
            if n < LOST {
                lost[n] = v.emit.at.expect("placed");
                n += 1;
            }
        }
        if n > 0 && self.probe.open() < OPEN_SPACE && !self.ways.in_room(ear) {
            self.ways.look(world, ear, self.clock, self.settings.ring_rays, &lost[..n]);
        }
        // Every voice eases towards its way, heard again where it changed.
        let ease = 1.0 - (-dt / self.settings.occlusion_glide.max(1e-3)).exp();
        for i in 0..self.voices.len() {
            let Some(v) = self.voices[i].as_mut().filter(|v| live(v)) else { continue };
            if v.way == v.aim && !v.rehear {
                continue;
            }
            v.rehear = false;
            if let Some(at) = v.emit.at {
                ways::ease(&mut v.way, &v.aim, at, ear, ease, ways::TURN * dt);
            }
            let v = self.voices[i].as_ref().expect("live");
            let heard = self.hear(v);
            let audible = heard.loudness() * v.volume * gains[self.bank.get(v.sound).bus as usize];
            let v = self.voices[i].as_mut().expect("live");
            (v.heard, v.audible) = (heard, audible);
        }

        // Rank the audible: the first are mixed.
        let mut order = std::mem::take(&mut self.order);
        order.clear();
        order.extend((0..self.voices.len()).filter(|&i| {
            self.voices[i].as_ref().is_some_and(|v| {
                live(v)
                    && v.audible >= threshold
                    && (v.emit.at.is_none() || !self.bank.get(v.sound).def.spatial || v.due.is_finite())
            })
        }));
        order.sort_unstable_by(|&a, &b| {
            let (a, b) = (self.voices[a].as_ref().unwrap(), self.voices[b].as_ref().unwrap());
            let (pa, pb) = (self.bank.get(a.sound).def.priority, self.bank.get(b.sound).def.priority);
            pb.cmp(&pa).then(b.audible.total_cmp(&a.audible))
        });
        let chosen = order.len().min(self.settings.voices);
        self.keep.clear();
        self.keep.resize(self.voices.len(), false);
        for &i in &order[..chosen] {
            self.keep[i] = true;
        }
        // Off the mixer: whatever is not chosen.
        for (v, &kept) in self.voices.iter_mut().zip(&self.keep) {
            let Some(v) = v.as_mut() else { continue };
            if !kept && let Some(s) = v.slot.take() {
                self.out.stop(s as u32, self.settings.fade);
                self.slots[s] = Slot::Releasing(self.clock + self.settings.fade as f64 + 0.02);
            }
        }
        for &i in &order[..chosen] {
            let v = self.voices[i].as_ref().expect("ranked");
            let params = self.params(v);
            if let Some(s) = v.slot {
                if params.differs(&v.sent) {
                    self.out.set(s as u32, &params);
                    self.voices[i].as_mut().expect("ranked").sent = params;
                }
                continue;
            }
            // Onto the mixer, where it would be by now.
            let seconds_in = (v.played - v.offset) / v.sample_rate as f64;
            let left = (v.frames - v.played) / v.sample_rate as f64;
            let fresh = (0.0..=0.03).contains(&seconds_in);
            if !v.looping && !fresh && left < 0.25 {
                self.retire(i, 0.0);
                continue;
            }
            let Some(s) = self.slots.iter().position(|s| matches!(s, Slot::Free)) else { continue };
            let entry = self.bank.get(v.sound);
            let mut flags = 0;
            if v.looping {
                flags |= command::LOOP;
            }
            if entry.def.spatial && v.emit.at.is_some() {
                flags |= command::SPATIAL;
            }
            let fade_in = match (v.looping, fresh) {
                (_, false) => self.settings.fade_in,
                (true, true) => 0.02,
                // Started into its sound on purpose: a touch of fade, so it does not click.
                (false, true) if v.played > 0.0 => 0.003,
                (false, true) => 0.0,
            };
            self.out.play(s as u32, v.sample, entry.bus, flags, v.played as f32, fade_in, &params);
            let duck = entry.duck.filter(|_| fresh && !v.ducked);
            let scale = (v.audible * 2.0).min(1.0);
            if let Some(duck) = duck {
                if self.duckers.len() == DUCKERS {
                    let oldest = (0..DUCKERS)
                        .max_by(|&a, &b| self.duckers[a].age.total_cmp(&self.duckers[b].age))
                        .expect("full");
                    self.duckers.swap_remove(oldest);
                }
                self.duckers.push(Ducker { duck, scale, age: 0.0 });
            }
            self.slots[s] = Slot::Busy;
            let v = self.voices[i].as_mut().expect("ranked");
            v.slot = Some(s);
            v.sent = params;
            v.ducked |= duck.is_some();
        }
        self.order = order;

        // Buses, the world, the space, the master.
        self.duck_levels();
        for (b, (_, def)) in self.bank.buses().iter().enumerate() {
            let gain = self.bus_gain(b);
            // A duck that has let go is sent exactly, whatever the dead band.
            let released = self.ducks[b] == 0.0 && gain != self.sent_buses[b];
            if self.sent_buses[b].is_nan() || (gain - self.sent_buses[b]).abs() > 0.002 || released {
                self.out.bus(b as u32, gain, def.world);
                self.sent_buses[b] = gain;
            }
        }
        let (cutoff, gain) = self.world_now();
        let (sent_cutoff, sent_gain) = self.sent_world;
        // A muffle that has just ended is sent exactly, whatever the dead band.
        let ended = self.muffled && self.muffles.is_empty();
        self.muffled = !self.muffles.is_empty();
        if sent_cutoff.is_nan()
            || (cutoff / sent_cutoff - 1.0).abs() > 0.01
            || (gain - sent_gain).abs() > 0.005
            || ended
        {
            self.out.world(cutoff, gain);
            self.sent_world = (cutoff, gain);
        }
        if self.sent_space.is_none_or(|s| s.differs(&self.space)) {
            self.out.reverb(self.space.decay, self.space.damping, self.space.wet);
            self.sent_space = Some(self.space);
        }
        if self.sent_master.is_nan() || (self.master - self.sent_master).abs() > 0.002 {
            self.out.master(self.master * HEADROOM);
            self.sent_master = self.master;
        }

        let mut stats = Stats {
            refused: self.stats.refused,
            merged: self.stats.merged,
            stolen: self.stats.stolen,
            asked,
            lines: self.ways.lines,
            rays: probed + self.ways.rays,
            gathers: self.ways.gathers,
            ..Stats::default()
        };
        for v in self.voices.iter().flatten().filter(|v| !v.spent) {
            if v.wait > 0.0
                || (v.due == f64::NEG_INFINITY
                    && v.audible >= threshold
                    && v.emit.at.is_some()
                    && self.bank.get(v.sound).def.spatial)
            {
                stats.waiting += 1;
            } else if v.slot.is_some() {
                stats.mixed += 1;
            } else {
                stats.silent += 1;
            }
        }
        stats.words = self.out.words.len();
        self.stats = stats;
        self.frame += 1;
    }

    /// The commands written since last taken, borrowed until the next mutable call, the samples
    /// let go since last ([`Audio::unload`]) last of all. The two command buffers are reused,
    /// including their capacity, across frames.
    pub fn take_commands(&mut self) -> &[u32] {
        for id in self.unloads.drain(..) {
            self.out.unload(id, self.settings.fade);
        }
        std::mem::swap(&mut self.taken, &mut self.out.words);
        self.out.clear();
        &self.taken
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }
}

fn compare_importance(a: (u8, f32), b: (u8, f32)) -> std::cmp::Ordering {
    a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
}
