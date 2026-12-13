//! Drawing each entity on its own clock: the one accessor everything drawn or heard reads.
//!
//! A client shows two clocks at once ([`crate::view`]): the **predicted present**, where the
//! player's own body is drawn (and what it drives, and what flies straight: what the prediction
//! has right), and the **timeline**, a buffer in the past, where everyone else is drawn from real
//! states. Which clock an entity is drawn on is a property of the entity, as in Unity Netcode's
//! predicted and interpolated ghosts, decided once here and never at the place that draws it:
//!
//! - the player's own: its avatar ([`Present::avatar`]) and what else it drives
//!   ([`Present::inhabited`]) are **predicted**, drawn where their smoothing has them (between local
//!   ticks, corrections eased out: [`crate::Smoother`]);
//! - what the game says is interpolated ([`Present::interpolated`]: other players, monsters) is
//!   drawn from the **timeline** while there is one, played back between two real states (teleports
//!   snap, steps eased out by [`crate::Steps`]);
//! - anything else is drawn from the **predicted present**, a frame `alpha` of the way through its
//!   tick: where it is, back along its flight by what of its move is still to come.
//!
//! While a session only watches (a screening), nothing is predicted: everything with a timeline
//! is drawn from it.
//!
//! A [`Frame`] answers for one frame: which clock an entity is on ([`Frame::clock`]), the world it
//! is read from ([`Frame::world`], [`Frame::get`]), where it is drawn ([`Frame::position`]), a
//! value interpolated between its two states ([`Frame::between`]), and **how long ago something
//! happened as it is drawn**: a tick stamped on an entity (a phase begun, a cooldown started) is
//! an on-screen age on that entity's clock ([`Frame::age`]), and a signal's on the clock it is
//! shown on ([`Frame::signal_age`]: the predicted present's for the player's own, the timeline's
//! for the rest, `crate::signals`), so a blow or a burst goes off as its figures are drawn
//! reaching it (one about something drawn in the present, a shot, a prop, on the present's). The last
//! signal of a kind about an entity as of then is
//! [`Frame::last`] ([`crate::History`]). What the game stamps in its own time ([`Present::time`]:
//! one that may stand still while the kernel's ticks go on) is aged in it, on the clock its
//! entity is drawn on ([`Frame::time_age`]), or as what one did to another is shown
//! ([`Frame::shown_age`]: at once if it is the player's, [`Frame::behind`] later if not).
//!
//! Ticks here are the kernel's, fractional: a world at tick `T` is the state after `T` steps, and
//! a frame `alpha` of the way from the predicted present's last local tick to its newest is drawn
//! at `T - 1 + alpha`, as the timeline draws `sample.clock()`. A signal emitted by the step from
//! `t` (its key's tick) happens at `t`: it is due, and its age is 0, as that step is drawn.

use integra_kernel::math::Vec3;
use integra_kernel::{ActorId, Component, EntityId, Game, Schema, Signal, World};

use crate::history::History;
use crate::signals::Shown;
use crate::view::{Sample, Steps};

/// What a game's presentation tells a client session of its world (implemented by a type of the
/// presentation, `type Game` naming the rules, as `integra_kernel::Presenter` is, so the rules
/// carry none of it).
pub trait Present: 'static {
    type Game: Game;

    /// The fastest anything legitimately moves on screen, in m/s: a drawn move faster than this
    /// in one frame (and short of a teleport) is an on-screen jump ([`crate::ClientSession::observe`]).
    const FASTEST: f32;

    /// The body `actor` plays, drawn in the predicted present where its smoothing has it.
    fn avatar(world: &World, actor: ActorId) -> Option<EntityId> {
        Self::Game::actor_entity(world, actor)
    }

    /// Other bodies `actor` drives with its own commands (a beast it possesses), drawn as its
    /// avatar is, each smoothed apart.
    fn inhabited(_world: &World, _actor: ActorId) -> Vec<EntityId> {
        Vec::new()
    }

    /// Where `id` is (the middle of its box) and how fast it moves, if it is anywhere.
    fn motion(world: &World, id: EntityId) -> Option<(Vec3, Vec3)>;

    /// Whether `id`, when it is not the player's own, is drawn from the timeline (interpolated
    /// between real states) rather than in the predicted present.
    fn interpolated(world: &World, id: EntityId) -> bool;

    /// What the timeline eases the steps of ([`crate::Steps`]): each with its position and
    /// velocity.
    fn stepped(_world: &World) -> Vec<(EntityId, Vec3, Vec3)> {
        Vec::new()
    }

    /// Whether the tick that made `world` moved anything (a tick the game's time stood still
    /// moves nothing: the smoothing does not step).
    fn moved(_world: &World) -> bool {
        true
    }

    /// Where `id` was at fractional tick `tick`, from a record of the ticks between two states
    /// that `world` (the newer) keeps, when the states drawn between are more than a tick apart
    /// (a coalesced state): interpolating the two alone would cut corners. None: interpolate.
    fn recorded(_world: &World, _id: EntityId, _tick: f64) -> Option<Vec3> {
        None
    }

    /// The game's own time in `world`, in ticks: what its rules stamp a moment with and measure
    /// from (a phase begun, a blow dealt). The kernel's tick, unless the game's time may stand
    /// still while the kernel's ticks go on (time held): then the ticks it moved, which the ages
    /// of [`Frame::time_age`] and [`Frame::shown_age`] are counted in.
    fn time(world: &World) -> u64 {
        world.tick()
    }
}

/// The clock an entity is drawn on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    /// The predicted present.
    Predicted,
    /// The timeline's past.
    Timeline,
}

/// One frame of drawing (see the [module docs](self)).
pub struct Frame<'a, P: Present> {
    present: &'a World,
    alpha: f32,
    sample: Option<Sample<'a, P::Game>>,
    steps: Option<&'a Steps>,
    /// The player's own (its avatar first), each where its smoothing draws it.
    own: Vec<(EntityId, Option<Vec3>)>,
    history: &'a History,
    watching: bool,
}

impl<'a, P: Present> Frame<'a, P> {
    /// A frame of `present` alone, `alpha` of the way through its tick, nobody's own and nothing
    /// on a timeline (a cut-scene's world, a level shown before playing), with what was shown
    /// happening in it.
    pub fn present(present: &'a World, alpha: f32, history: &'a History) -> Frame<'a, P> {
        Frame { present, alpha, sample: None, steps: None, own: Vec::new(), history, watching: false }
    }

    pub(crate) fn new(
        present: &'a World,
        alpha: f32,
        timeline: Option<(Sample<'a, P::Game>, &'a Steps)>,
        own: Vec<(EntityId, Option<Vec3>)>,
        history: &'a History,
        watching: bool,
    ) -> Frame<'a, P> {
        let (sample, steps) = timeline.map_or((None, None), |(s, steps)| (Some(s), Some(steps)));
        Frame { present, alpha, sample, steps, own, history, watching }
    }

    /// The predicted present (the world drawn when there is no session).
    pub fn present_world(&self) -> &'a World {
        self.present
    }

    /// How far through its tick the predicted present is drawn.
    pub fn alpha(&self) -> f32 {
        self.alpha
    }

    /// The timeline's two states around its clock, if there is a timeline.
    pub fn sample(&self) -> Option<&Sample<'a, P::Game>> {
        self.sample.as_ref()
    }

    /// The world everything drawn from the timeline is read from (its newer state), else the
    /// present.
    pub fn past_world(&self) -> &'a World {
        self.sample.as_ref().map_or(self.present, |s| s.to.world())
    }

    /// What was shown happening.
    pub fn history(&self) -> &'a History {
        self.history
    }

    /// The player's avatar, if it plays one.
    pub fn avatar(&self) -> Option<EntityId> {
        self.own.first().map(|(e, _)| *e)
    }

    /// Whether `id` is the player's own (its avatar, or a body it drives).
    pub fn is_own(&self, id: EntityId) -> bool {
        self.own.iter().any(|(e, _)| *e == id)
    }

    /// Whether nothing is predicted (a screening watched).
    pub fn watching(&self) -> bool {
        self.watching
    }

    /// The clock `id` is drawn on.
    pub fn clock(&self, id: EntityId) -> Clock {
        if self.is_own(id) {
            return Clock::Predicted;
        }
        match &self.sample {
            Some(sample) => {
                let world = if sample.to.world().contains(id) { sample.to.world() } else { self.present };
                if self.watching || P::interpolated(world, id) { Clock::Timeline } else { Clock::Predicted }
            }
            None => Clock::Predicted,
        }
    }

    /// The fractional tick `clock` is drawn at ([module docs](self)).
    pub fn tick(&self, clock: Clock) -> f64 {
        match (clock, &self.sample) {
            (Clock::Timeline, Some(sample)) => sample.clock(),
            _ => self.present.tick() as f64 - 1.0 + self.alpha as f64,
        }
    }

    /// The fractional tick `id` is drawn at.
    pub fn tick_of(&self, id: EntityId) -> f64 {
        self.tick(self.clock(id))
    }

    /// The clock signal `s` is shown on: the predicted present's for the player's own (while it
    /// plays, [`Shown::own`]); else the clock of what it is about (its first party: a figure drawn
    /// in the past, a shot drawn in the present), the timeline's for what is about nothing.
    pub fn signal_clock(&self, s: &Shown) -> Clock {
        match s.key.parties[0] {
            _ if self.watching => Clock::Timeline,
            _ if s.own => Clock::Predicted,
            EntityId::NONE => Clock::Timeline,
            subject => self.clock(subject),
        }
    }

    /// The fractional tick signal `s`'s clock is drawn at ([`History::release`] judges its moment
    /// by it).
    pub fn signal_tick(&self, s: &Shown) -> f64 {
        self.tick(self.signal_clock(s))
    }

    /// Seconds since tick `tick` on `id`'s clock, as it is drawn (negative: not yet).
    pub fn age(&self, id: EntityId, tick: u64) -> f32 {
        ((self.tick_of(id) - tick as f64) / P::Game::TICK_HZ as f64) as f32
    }

    /// Seconds since signal `s` happened, as it is shown (negative: not yet).
    pub fn signal_age(&self, s: &Shown) -> f32 {
        ((self.signal_tick(s) - s.key.tick as f64) / P::Game::TICK_HZ as f64) as f32
    }

    /// Seconds the timeline (everyone else, as drawn) is drawn behind the predicted present: none
    /// without a timeline.
    pub fn behind(&self) -> f32 {
        let ticks = self.tick(Clock::Predicted) - self.tick(Clock::Timeline);
        (ticks.max(0.0) / P::Game::TICK_HZ as f64) as f32
    }

    /// Whether what `by` did to `on` (either may be [`EntityId::NONE`]) is the player's to see at
    /// once, on the predicted present's clock, rather than on the timeline's: the player's own
    /// did it or took it.
    pub fn is_yours(&self, by: EntityId, on: EntityId) -> bool {
        let own = |e: EntityId| e != EntityId::NONE && self.is_own(e);
        own(by) || own(on)
    }

    /// Seconds since tick `tick` of the game's own time ([`Present::time`]) as `clock` draws it
    /// (negative: not yet): the predicted present's time drawn `alpha` through its tick, less
    /// [`Frame::behind`] on the timeline. So a tick the game's time stood still ages nothing.
    pub fn time_age_on(&self, clock: Clock, tick: u64) -> f32 {
        let drawn = P::time(self.present) as f64 - 1.0 + self.alpha as f64;
        let age = ((drawn - tick as f64) / P::Game::TICK_HZ as f64) as f32;
        if clock == Clock::Timeline { age - self.behind() } else { age }
    }

    /// Seconds since `id`'s own tick `tick` of the game's time (a phase of its move begun,
    /// something it was stamped with), on the clock `id` is drawn on ([`Frame::time_age_on`]):
    /// [`Frame::age`], in the game's time rather than the kernel's ticks.
    pub fn time_age(&self, id: EntityId, tick: u64) -> f32 {
        self.time_age_on(self.clock(id), tick)
    }

    /// Seconds since what `by` did to `on` at tick `tick` of the game's time happened, as it is
    /// shown: on the predicted present's clock if it is the player's ([`Frame::is_yours`]), else
    /// on the timeline's, [`Frame::behind`] later ([`Frame::time_age_on`]).
    pub fn shown_age(&self, tick: u64, by: EntityId, on: EntityId) -> f32 {
        self.time_age_on(if self.is_yours(by, on) { Clock::Predicted } else { Clock::Timeline }, tick)
    }

    /// The last signal of kind `T` whose subject is `party` (`Shown::of_subject`) as of the tick
    /// `party` is drawn at, with how long before then it happened ([`History::last`]): what the
    /// entity drawn has been through by now.
    pub fn last<T: Signal>(&self, schema: &Schema, party: EntityId) -> Option<(T, f32)> {
        let tick = self.tick_of(party);
        let rate = P::Game::TICK_HZ as f64;
        self.history.last::<T>(schema, party, tick).map(|(s, value)| (value, ((tick - s.key.tick as f64) / rate) as f32))
    }

    /// The last signal of kind `T` whose subject is `party` whose moment has come on its own clock,
    /// with its age as it is shown ([`History::last_shown`]): what the player has seen happen to it.
    pub fn last_shown<T: Signal>(&self, schema: &Schema, party: EntityId) -> Option<(T, f32)> {
        self.history.last_shown::<T>(schema, party).map(|(s, value)| (value, self.signal_age(s)))
    }

    /// How far through its tick `id`'s clock is drawn: the present's alpha, or the timeline's.
    pub fn alpha_of(&self, id: EntityId) -> f32 {
        match (self.clock(id), &self.sample) {
            (Clock::Timeline, Some(sample)) => sample.alpha,
            _ => self.alpha,
        }
    }

    /// The world `id` is read from: the timeline's newer state, or the present.
    pub fn world(&self, id: EntityId) -> &'a World {
        match (self.clock(id), &self.sample) {
            (Clock::Timeline, Some(sample)) => sample.to.world(),
            _ => self.present,
        }
    }

    /// `id`'s `C`, as of its clock.
    pub fn get<C: Component>(&self, id: EntityId) -> Option<&'a C> {
        self.world(id).get::<C>(id)
    }

    /// `id`'s `C` in the two states its clock is drawn between, and how far between them: the
    /// timeline's (the older one's `C`, the newer's where the older has none), or the present's
    /// twice (the prediction keeps no state before its newest), 1 of the way.
    pub fn between<C: Component>(&self, id: EntityId) -> Option<(&'a C, &'a C, f32)> {
        match (self.clock(id), &self.sample) {
            (Clock::Timeline, Some(sample)) => {
                let to = sample.to.world().get::<C>(id)?;
                Some((sample.from.world().get::<C>(id).unwrap_or(to), to, sample.alpha))
            }
            _ => self.present.get::<C>(id).map(|c| (c, c, 1.0)),
        }
    }

    /// Where `id` is drawn (see the [module docs](self)), if it is anywhere.
    pub fn position(&self, id: EntityId) -> Option<Vec3> {
        if let Some((_, smoothed)) = self.own.iter().find(|(e, _)| *e == id) {
            return smoothed.or_else(|| P::motion(self.present, id).map(|(at, _)| at));
        }
        match (self.clock(id), &self.sample) {
            (Clock::Timeline, Some(sample)) => {
                let recorded = (sample.to.tick() - sample.from.tick() > 1)
                    .then(|| P::recorded(sample.to.world(), id, sample.clock()))
                    .flatten();
                let at = recorded.or_else(|| sample.position(id, |w, id| P::motion(w, id).map(|(at, _)| at)))?;
                Some(at - self.steps.map_or(Vec3::ZERO, |steps| steps.offset_at(id, sample)))
            }
            _ => {
                let (at, velocity) = P::motion(self.present, id)?;
                Some(at - velocity * ((1.0 - self.alpha) / P::Game::TICK_HZ as f32))
            }
        }
    }

    /// How fast `id` moves, as of its clock.
    pub fn velocity(&self, id: EntityId) -> Option<Vec3> {
        P::motion(self.world(id), id).map(|(_, v)| v)
    }
}

