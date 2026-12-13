//! A body at rest costs nothing to move: the step that would change nothing is not taken.
//!
//! Most bodies, most ticks, stand where they stood (asleep, waiting, reading, dead until the round
//! ends). Their step asks the ground under them and the walls round them only to put them back
//! where they were.
//!
//! A step is a pure function of what it is given: everything but the solids (the body, the
//! settings, all of what the ground is: its [`Stance`], which whoever steps a kind of body says;
//! [`Words`] holds one as plain words) and, of the solids, those it is given or looks at within a
//! box ([`Among`]: [`crate::Moved::looked`], or the reach it gathers them in). So a step that was
//! once taken and changed nothing changes nothing whenever all of that is the same again to the
//! bit, and is skipped: [`Rests::known`] finds the stance and compares the solids near that box (a
//! step that looked everywhere, as that of a body stuck in a solid does, is kept with the whole
//! set of solids, [`Among::whole`], and holds while it is the same allocation). Nothing is
//! assumed about what a body is doing: a wish, a shove, a blow, ground changed anywhere, a solid
//! appearing or going within what the step looked at all make a stance never seen before, and that
//! step is taken.
//!
//! What is kept is a memo, not state, and it is the world's (`World::derived`), not the thread's
//! that stepped it: a server steps a world on whichever thread is free, and each finds there what
//! the others kept. No snapshot, hash or recording knows of it, a fork starts with none, and a
//! world stepped with it, with none, or with half of one is the same world to the bit: every
//! stance says all of what its step was worked out from. [`set_resting`] has a world's rules take
//! every step anyway, or take the steps they would skip and check that they change nothing.

use crate::{Body, CharacterSettings, EVERYWHERE};
use integra_kernel::World;
use integra_kernel::math::{Aabb, Vec3};
use integra_spatial::Hull;
use std::sync::{Arc, Mutex, MutexGuard};

/// What the rules do about a step known to change nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Resting {
    /// It is not taken: how a game runs.
    #[default]
    Skipped,
    /// Every step is taken, and none is remembered: the rules without this module.
    Stepped,
    /// It is taken all the same, and must change nothing (a panic otherwise).
    Checked,
}

/// What a world's rules do about steps known to change nothing, and how many times that was set:
/// what every kind of body's steps are kept under ([`Rests::of`] forgets those kept before it was
/// last set).
#[derive(Default)]
struct Switch(Mutex<(Resting, u64)>);

/// Have `world`'s rules do `mode` about steps known to change nothing, from now on, knowing none
/// yet (a test's switch). The world's own: a fork of it does what a game does.
pub fn set_resting(world: &World, mode: Resting) {
    let switch = world.derived::<Switch>();
    let mut set = switch.0.lock().expect("no panic holds it");
    *set = (mode, set.1 + 1);
}

/// Everything a kind of body's step is worked out from but the solids, to the bit: equal stances
/// among equal solids (those the step looks at, [`Among`]) step alike. Equality is of bits, never
/// of numbers (a zero is not its negative, and what is not a number is itself).
pub trait Stance: Copy + PartialEq + Send + 'static {
    /// Give `mix` what tells it from most other stances (where it is looked for among those kept).
    fn mix(&self, mix: &mut dyn FnMut(u64));
}

/// The solids a step is taken among, as the step is given them.
pub trait Among {
    /// The whole set of solids, as one allocation (a world's indexed blocks): what a step that
    /// looked everywhere is kept with.
    type Whole: Send + Sync + 'static;
    fn whole(&self) -> &Arc<Self::Whole>;
    /// Those of the whole set a step that looks at no solid outside `looked` meets, in the order
    /// it meets them. Never asked about [`EVERYWHERE`].
    fn blocks_in(&self, looked: &Aabb, each: &mut dyn FnMut(&Hull));
    /// The solids after those such a step meets (every one of them for [`EVERYWHERE`]), in order.
    fn others_in(&self, looked: &Aabb, each: &mut dyn FnMut(&Hull));
}

/// A stance as plain words: a body to the bit, its settings, the keys of what its ground is and
/// anything else a step is worked out from ([`Words::with`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Words<const N: usize> {
    pub keys: [u64; 8],
    pub words: [u32; N],
    pub used: u32,
}

impl<const N: usize> Words<N> {
    /// `body` about to step with `settings`, the ground's keys `keys` (`None`: no ground).
    pub fn new(keys: Option<[u64; 7]>, body: &Body, settings: &CharacterSettings) -> Words<N> {
        let mut stance = Words { keys: [0; 8], words: [0; N], used: 0 };
        if let Some(keys) = keys {
            stance.keys[..7].copy_from_slice(&keys);
            stance.keys[7] = 1;
        }
        stance.with(&bits(body));
        stance.with(&[
            settings.dt.to_bits(),
            settings.gravity.to_bits(),
            settings.terminal_speed.to_bits(),
            settings.min_vertical_speed.map_or(0, f32::to_bits),
            u32::from(settings.min_vertical_speed.is_some()),
            settings.step_height.to_bits(),
            settings.skin.to_bits(),
            settings.sink.to_bits(),
            settings.snap.to_bits(),
            settings.clear_flags,
            settings.terrain_gravity.to_bits(),
            settings.walkable.to_bits(),
        ]);
        stance
    }

    /// With `more` words too.
    pub fn with(&mut self, more: &[u32]) -> &mut Words<N> {
        let at = self.used as usize;
        assert!(at + more.len() <= N, "a stance of {N} words holds no more");
        self.words[at..at + more.len()].copy_from_slice(more);
        self.used += more.len() as u32;
        self
    }
}

impl<const N: usize> Stance for Words<N> {
    fn mix(&self, mix: &mut dyn FnMut(u64)) {
        self.keys.iter().for_each(|&k| mix(k));
        self.words[..self.used as usize].iter().for_each(|&w| mix(u64::from(w)));
    }
}

/// `body` to the bit: what a step that changed nothing leaves as it was.
pub fn bits(body: &Body) -> [u32; 10] {
    let v = |v: Vec3| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
    let (p, s, h) = (v(body.pos), v(body.vel), v(body.half));
    [p[0], p[1], p[2], s[0], s[1], s[2], h[0], h[1], h[2], body.flags]
}

/// A world's steps of one kind of body known to change nothing, and how many it met: the world's
/// own (`World::derived`), whichever thread steps it. Behind a lock only the thread stepping the
/// world takes (once a body's step), so never waited for.
struct Kept<S, W> {
    /// How many times the world's [`Switch`] had been set when these were kept.
    set: u64,
    rested: u64,
    /// [`SLOTS`] places once a step is kept, none before: a world with no such body keeps nothing.
    steps: Vec<Option<Box<Rest<S>>>>,
    /// The whole set the kept steps that looked everywhere were taken among ([`Rests::keep`]).
    whole: Option<Arc<W>>,
}

struct Table<S, W>(Mutex<Kept<S, W>>);

impl<S, W> Default for Table<S, W> {
    fn default() -> Self {
        Table(Mutex::new(Kept { set: 0, rested: 0, steps: Vec::new(), whole: None }))
    }
}

/// A step that changed nothing.
struct Rest<S> {
    stance: S,
    /// The box outside which it looked at no solid.
    looked: Aabb,
    /// The solids it met ([`Among`]), in order, to the bit ([`words`]); of a step that looked
    /// everywhere, those after the whole set (`Kept::whole` is that).
    solids: Vec<u32>,
}

/// Places a world keeps steps in (a power of two), and how many in a row a stance may be in.
const SLOTS: usize = 1024;
const WAYS: usize = 4;

/// Where `stance` is looked for first among a world's kept steps, and which of the places after
/// that one it takes from another when all are taken.
fn place(stance: &impl Stance) -> (usize, usize) {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    stance.mix(&mut |v: u64| {
        h = (h ^ v).wrapping_mul(0x0000_0100_0000_01b3);
        h ^= h >> 32;
    });
    ((h as usize) & (SLOTS - 1), (h >> 40) as usize % WAYS)
}

/// A solid to the bit: its box, how many planes cut it, and those.
fn words(hull: &Hull, mut put: impl FnMut(u32)) {
    let v = |v: Vec3| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
    v(hull.bounds.min).into_iter().chain(v(hull.bounds.max)).for_each(&mut put);
    put(hull.cuts().len() as u32);
    for cut in hull.cuts() {
        v(cut.normal).into_iter().for_each(&mut put);
        put(cut.offset.to_bits());
    }
}

/// A world's steps of the bodies whose stance is `S` (among solids whose whole set is a `W`) known
/// to change nothing, and what its rules do about them this tick.
pub struct Rests<S, W> {
    mode: Resting,
    table: Arc<Table<S, W>>,
}

impl<S: Stance, W: Send + Sync + 'static> Rests<S, W> {
    /// `world`'s, as its rules were last told to keep them ([`set_resting`]).
    pub fn of(world: &World) -> Rests<S, W> {
        let (mode, set) = *world.derived::<Switch>().0.lock().expect("no panic holds it");
        let rests = Rests { mode, table: world.derived::<Table<S, W>>() };
        let mut kept = rests.kept();
        if kept.set != set {
            kept.set = set;
            kept.steps.clear();
            kept.whole = None;
        }
        drop(kept);
        rests
    }

    fn kept(&self) -> MutexGuard<'_, Kept<S, W>> {
        self.table.0.lock().expect("no panic holds it")
    }

    /// What the world's rules do about steps known to change nothing.
    pub fn mode(&self) -> Resting {
        self.mode
    }

    /// How many steps the world's rules knew to change nothing (and skipped, or checked) so far.
    pub fn rested(&self) -> u64 {
        self.kept().rested
    }

    /// Whether the step from `stance` among `among` is known to change nothing: it was taken from
    /// this stance before, changed nothing, and the solids it would meet are the same ones in the
    /// same order. One that is counts ([`Rests::rested`]).
    pub fn known(&self, stance: &S, among: &impl Among<Whole = W>) -> bool {
        let (first, _) = place(stance);
        let mut kept = self.kept();
        if kept.steps.is_empty() {
            return false;
        }
        let Some(rest) = (0..WAYS)
            .filter_map(|way| kept.steps[(first + way) & (SLOTS - 1)].as_deref())
            .find(|rest| rest.stance == *stance)
        else {
            return false;
        };
        let (mut at, mut same) = (0, true);
        let mut met = |hull: &Hull| {
            words(hull, |word| {
                same &= rest.solids.get(at) == Some(&word);
                at += 1;
            });
        };
        if rest.looked == EVERYWHERE {
            if !kept.whole.as_ref().is_some_and(|whole| Arc::ptr_eq(whole, among.whole())) {
                return false;
            }
        } else {
            among.blocks_in(&rest.looked, &mut met);
        }
        among.others_in(&rest.looked, &mut met);
        if !same || at != rest.solids.len() {
            return false;
        }
        kept.rested += 1;
        true
    }

    /// Keep that the step from `stance` among `among`, which looked at none of its solids outside
    /// `looked`, changed nothing. One that looked everywhere (a body in a solid, taken out of it
    /// and put back: every tick, where it is stuck) is kept with the whole set itself, and only
    /// those of the whole set last kept so.
    pub fn keep(&self, stance: S, looked: Aabb, among: &impl Among<Whole = W>) {
        let mut seen = Vec::new();
        let mut met = |hull: &Hull| words(hull, |word| seen.push(word));
        let everywhere = looked == EVERYWHERE;
        if !everywhere {
            among.blocks_in(&looked, &mut met);
        }
        among.others_in(&looked, &mut met);
        let rest = Some(Box::new(Rest { stance, looked, solids: seen }));
        let (first, taken) = place(&stance);
        let mut kept = self.kept();
        if kept.steps.is_empty() {
            kept.steps.resize_with(SLOTS, || None);
        }
        let made = among.whole();
        if everywhere && !kept.whole.as_ref().is_some_and(|whole| Arc::ptr_eq(whole, made)) {
            for step in &mut kept.steps {
                if step.as_ref().is_some_and(|rest| rest.looked == EVERYWHERE) {
                    *step = None;
                }
            }
            kept.whole = Some(made.clone());
        }
        let places = || (0..WAYS).map(|way| (first + way) & (SLOTS - 1));
        // Where this stance is already (with other solids round it), else a free place, else
        // another's.
        let place = places()
            .find(|&p| kept.steps[p].as_ref().is_some_and(|r| r.stance == stance))
            .or_else(|| places().find(|&p| kept.steps[p].is_none()))
            .unwrap_or((first + taken) & (SLOTS - 1));
        kept.steps[place] = rest;
    }
}
