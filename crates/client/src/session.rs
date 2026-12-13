//! A client's stay in one world, whole: the prediction, the timeline, the smoothing, and what
//! was shown happening, run as one loop the game supplies only its commands to.
//!
//! Every client of every game assembles the same parts the same way, so a [`ClientSession`] holds
//! the assembly (a driver keeps one per partition it is in: a move starts another):
//!
//! - **The fixed-step loop** ([`ClientSession::advance`]): the frame's time, run at the rate the
//!   [`Pace`](crate::Pace) asks, owes local ticks; each is predicted and its command sent at once.
//!   A frame owing more than a tenth of a second of ticks (a hitch, a hidden tab) runs that many
//!   and lets the rest go: the server has already repeated the last command for them. While the
//!   link has stalled ([`Predictor::stalled`]) no tick runs and the frame's time is let go every
//!   frame, so what is drawn between the last two ticks stays put instead of shaking. Each
//!   command is told when the timeline drew everyone else, as of the frame before (lag
//!   compensation: what a shot meets is where its shooter saw them).
//! - **The smoothing of the player's own** ([`crate::Smoother`]): its avatar, followed from body
//!   to body (a body switched to starts where it stands and is said, [`ClientSession::switched`]),
//!   and every body it drives besides ([`Present::inhabited`]), each smoothed apart; a tick the
//!   game's time stood still steps none of them.
//! - **The timeline**: every state that arrives is buffered (and the steps it shows eased,
//!   [`crate::Steps`]), however many come in one frame; **only the newest of a frame is
//!   reconciled** ([`ClientSession::receive`]: the others only show what they said happened), as
//!   reconciling one costs what it replays and the newest makes the older moot.
//! - **Corrections, classified**: a state that moved the player's avatar at a tick already
//!   predicted is a *disturbance* when what others did to it changed (`Game::disturbance`: a hit
//!   no prediction could know) and a *misprediction* otherwise ([`Correction`]); both counted.
//! - **What happened**, kept on the clocks it is drawn on ([`crate::History`]): fed from the
//!   predictor, withdrawn where the server says so, released each frame.
//! - **On-screen jumps** ([`ClientSession::observe`]): a drawn move too long for one frame that is
//!   no teleport, counted as smoothness is measured.
//! - **What a frame draws from** ([`ClientSession::presence`]): its worlds, in the era the driver
//!   says (moved on whenever another world comes: a new session, a screening, a timeline started
//!   over), which is all the maps kept per entity need to forget it ([`crate::EntityMap`]).
//!
//! What it draws is [`ClientSession::frame`], every entity on its clock ([`crate::present`]). A
//! session only watching (a screening) runs no local ticks ([`ClientSession::watch`]): nothing is
//! predicted, everything is drawn from the timeline.

use std::collections::BTreeMap;

use integra_kernel::math::{TELEPORT_DISTANCE, Vec3};
use integra_kernel::{ActorId, EntityId, Game, Partition, SignalKey, SnapshotError, World};
use integra_protocol::{ClientMsg, StateMsg};

use crate::entities::Presence;
use crate::history::History;
use crate::present::{Frame, Present};
use crate::signals::Shown;
use crate::view::{Smoother, Steps, Timeline};
use crate::{Predictor, Reconciled, Settings};

/// How long what happened is kept behind the newest signal, in seconds: longer than anything
/// shows one, and than the timeline is ever behind.
const KEEP_SECONDS: u64 = 8;

/// Why a state moved the player's avatar at a tick already predicted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// Nothing another did to it changed (`Game::disturbance`): the prediction was wrong.
    Misprediction,
    /// Another did something to it the prediction could not know of (a hit).
    Disturbance,
}

impl Cause {
    pub fn name(self) -> &'static str {
        match self {
            Cause::Misprediction => "misprediction",
            Cause::Disturbance => "disturbance",
        }
    }
}

/// A state that moved the player's avatar at a tick already predicted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Correction {
    pub cause: Cause,
    /// The predicted tick it was moved at.
    pub tick: u64,
    /// Where the prediction had it, and where it is now.
    pub predicted: Vec3,
    pub now: Vec3,
}

impl Correction {
    pub fn distance(&self) -> f32 {
        (self.predicted - self.now).length()
    }
}

/// What reconciling the newest state of a frame came to ([`ClientSession::receive`]).
pub struct Reconciliation {
    /// Ticks replayed.
    pub replayed: u64,
    /// What the state did to the prediction (with why, if it was replayed).
    pub reconciled: Reconciled,
    /// How it moved the player's avatar, if it did.
    pub correction: Option<Correction>,
}

/// A drawn move too long for one frame, and no teleport ([`ClientSession::observe`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Jump {
    pub entity: EntityId,
    pub own: bool,
    pub distance: f32,
}

/// One stay in one world (see the [module docs](self)).
pub struct ClientSession<P: Present> {
    actor: ActorId,
    predictor: Predictor<P::Game>,
    timeline: Timeline<P::Game>,
    steps: Steps,
    /// The avatar followed, and how it is drawn.
    avatar: (EntityId, Smoother),
    /// The avatar was switched since [`ClientSession::switched`] last said so.
    switched: bool,
    /// The bodies it drives besides, each smoothed apart.
    inhabited: BTreeMap<EntityId, Smoother>,
    /// Local time not yet simulated, in seconds.
    accumulator: f64,
    watching: bool,
    history: History,
    corrections: u32,
    hits: u32,
    /// Where each thing observed was drawn last frame, and the jumps counted (own, others).
    drawn: BTreeMap<EntityId, Vec3>,
    jumps: (u32, u32),
    held_since: Option<f64>,
}

impl<P: Present> ClientSession<P> {
    /// A stay as `actor`, its inputs carrying `epoch` (`Predictor::moved`), the predictor set up as
    /// `settings` (the last session's: the link and the device are the same).
    pub fn new(actor: ActorId, epoch: u8, settings: Settings) -> Self {
        ClientSession {
            actor,
            predictor: Predictor::moved(actor, epoch).with_settings(settings),
            timeline: Timeline::new(),
            steps: Steps::new(),
            avatar: (EntityId::NONE, Smoother::default()),
            switched: false,
            inhabited: BTreeMap::new(),
            accumulator: 0.0,
            watching: false,
            history: History::new(KEEP_SECONDS * P::Game::TICK_HZ as u64),
            corrections: 0,
            hits: 0,
            drawn: BTreeMap::new(),
            jumps: (0, 0),
            held_since: None,
        }
    }

    /// The same, only watching: nothing predicted or sent, everything drawn from the timeline.
    pub fn watching(actor: ActorId, epoch: u8, settings: Settings) -> Self {
        ClientSession { watching: true, ..ClientSession::new(actor, epoch, settings) }
    }

    pub fn actor(&self) -> ActorId {
        self.actor
    }

    /// Whether it only watches.
    pub fn is_watching(&self) -> bool {
        self.watching
    }

    /// Follow `actor` from now on (watching, another fighter): drawn from where it stands.
    pub fn follow(&mut self, actor: ActorId) {
        if actor != self.actor {
            self.actor = actor;
            self.avatar = (EntityId::NONE, Smoother::default());
            self.drawn.clear();
        }
    }

    pub fn predictor(&self) -> &Predictor<P::Game> {
        &self.predictor
    }

    /// The predictor, to set up (its mode, its budget, the link measured).
    pub fn predictor_mut(&mut self) -> &mut Predictor<P::Game> {
        &mut self.predictor
    }

    pub fn timeline(&self) -> &Timeline<P::Game> {
        &self.timeline
    }

    /// The predicted present, once a state came.
    pub fn present(&self) -> Option<&World> {
        self.predictor.predicted().map(Partition::world)
    }

    /// What a frame draws from, for what is kept per entity ([`crate::entities`]), in `era` (the
    /// driver's: moved on whenever another world comes).
    pub fn presence(&self, era: u64) -> Presence<'_> {
        Presence::new(era, [self.present(), self.timeline.sample().map(|s| s.to.world())])
    }

    /// The server sends a state every `ticks` from now on (`ServerMsg::Rate`): the timeline's buffer
    /// follows at once ([`Timeline::declare_interval`]; the predictor is told apart,
    /// `Predictor::set_state_interval`).
    pub fn declare_interval(&mut self, ticks: u64) {
        self.timeline.declare_interval(ticks);
    }

    /// The timeline starts over (a screening sought elsewhere): another world as far as drawing
    /// goes (the driver moves its era on).
    pub fn restart_timeline(&mut self) {
        self.timeline = Timeline::new();
        self.steps = Steps::new();
        self.history.clear();
    }

    /// How far (0..1) the next local tick is due: frames come faster than ticks.
    pub fn alpha(&self) -> f32 {
        (self.accumulator * P::Game::TICK_HZ as f64).clamp(0.0, 1.0) as f32
    }

    /// The player's avatar in the present, and its body there.
    pub fn avatar(&self) -> Option<EntityId> {
        self.present().and_then(|w| P::avatar(w, self.actor))
    }

    /// Whether the avatar was switched to another body since this was last asked (a camera cuts
    /// to it).
    pub fn switched(&mut self) -> bool {
        std::mem::take(&mut self.switched)
    }

    /// The frame to draw (see [`crate::present`]).
    pub fn frame(&self) -> Frame<'_, P> {
        let alpha = self.alpha();
        let present = self.present();
        let mut own = Vec::new();
        if !self.watching && let Some(world) = present {
            if let Some(avatar) = P::avatar(world, self.actor) {
                let smoothed = (self.avatar.0 == avatar).then(|| self.avatar.1.position(alpha)).flatten();
                own.push((avatar, smoothed));
            }
            for (id, smoother) in &self.inhabited {
                own.push((*id, smoother.position(alpha)));
            }
        }
        let timeline = self.timeline.sample().map(|sample| (sample, &self.steps));
        match present {
            Some(world) => Frame::new(world, alpha, timeline, own, &self.history, self.watching),
            None => Frame::new(EMPTY.with(|w| *w.get_or_init(empty)), alpha, None, own, &self.history, self.watching),
        }
    }

    /// What was shown happening.
    pub fn history(&self) -> &History {
        &self.history
    }

    /// The signals whose moment came this frame, each once ([`History::release`]).
    pub fn cues(&self) -> &[Shown] {
        self.history.due()
    }

    /// The own signals already due that the server withdrew since the last frame.
    pub fn withdrawn(&self) -> &[SignalKey] {
        self.history.withdrawn()
    }

    /// Times a state moved the avatar with nothing to explain it (should stay 0), and times a
    /// hit did.
    pub fn corrections(&self) -> (u32, u32) {
        (self.corrections, self.hits)
    }

    /// On-screen jumps counted: of the player's own, of everyone else.
    pub fn jumps(&self) -> (u32, u32) {
        self.jumps
    }

    /// How long (in the caller's seconds) the prediction has held for a stalled link, if it does.
    pub fn held_for(&self, now: f64) -> Option<f64> {
        self.held_since.map(|since| now - since)
    }

    /// Run the local ticks this frame owes (`dt` seconds since the last, `now` the clock states'
    /// arrivals are measured on), each predicted with `command` (told the tick the timeline drew
    /// everyone else at, last frame) and sent at once with `send`; then advance the timeline and
    /// release what happened. Returns how many ticks ran.
    pub fn advance(
        &mut self,
        dt: f64,
        now: f64,
        mut command: impl FnMut(Option<f64>) -> <P::Game as Game>::Command,
        mut send: impl FnMut(&ClientMsg<<P::Game as Game>::Command>),
    ) -> u32 {
        let step = 1.0 / P::Game::TICK_HZ as f64;
        self.accumulator += dt * self.predictor.tick_rate_scale(dt);
        if self.predictor.stalled() {
            // Held: every frame lets its time go, not only one owing a whole tick, so the way
            // between the last two local ticks stays put (kept for frames shorter than a tick,
            // it would climb and snap back to 0, and the player would shake for as long as the
            // hold lasts).
            self.accumulator = 0.0;
        }
        let seen = self.timeline.clock();
        let mut ticks = 0;
        while self.accumulator >= step {
            if ticks == P::Game::TICK_HZ / 10 || self.predictor.stalled() {
                // Far behind (a hitch, a hidden tab), or stalled: let the time go. The server has
                // repeated the last command for those ticks already.
                self.accumulator = 0.0;
                break;
            }
            if let Some(message) = self.predictor.local_tick(command(seen)) {
                send(&message);
            }
            self.take_signals();
            self.follow_avatar();
            // A tick the game's time stood still moves nothing: the smoothing steps when it moves.
            let moved = self.present().is_none_or(P::moved);
            self.step_own(moved);
            self.accumulator -= step;
            ticks += 1;
        }
        self.held_since = self.predictor.stalled().then(|| self.held_since.unwrap_or(now));
        self.avatar.1.update(dt);
        for smoother in self.inhabited.values_mut() {
            smoother.update(dt);
        }
        self.timeline.advance(dt, now);
        self.release();
        ticks
    }

    /// One frame of only watching: no local ticks; how far through its tick the present is runs
    /// on from the newest state (a [`receive`](ClientSession::receive) starts it again) up to a
    /// whole tick; the timeline advances by `dt` at `rate` of real time (a replay's speed) to
    /// `now`.
    pub fn watch(&mut self, dt: f64, rate: f64, now: f64) {
        let step = 1.0 / P::Game::TICK_HZ as f64;
        self.accumulator = (self.accumulator + dt * rate).min(step);
        self.timeline.advance(dt * rate, now);
        self.release();
    }

    /// A frame in which neither [`advance`](ClientSession::advance) nor
    /// [`watch`](ClientSession::watch) runs (no link): only what is due is released, so this
    /// frame's cues are this frame's (none new) and nothing is played twice.
    pub fn idle(&mut self) {
        self.release();
    }

    /// A state arrived at `now` (the clock the timeline plays on). Every state is buffered for
    /// the timeline, and what it says happened shown; the `newest` of a frame's states is also
    /// reconciled with the prediction, and how that went said.
    pub fn receive(
        &mut self,
        state: &StateMsg,
        now: f64,
        newest: bool,
    ) -> Result<Option<Reconciliation>, SnapshotError> {
        if !newest {
            self.predictor.skip_state(state)?;
            self.take_signals();
            self.timeline.push_snapshot(&state.snapshot, now)?;
            self.observe_steps();
            return Ok(None);
        }
        let replayed = self.predictor.replayed();
        let reconciled = self.predictor.on_state(state)?;
        let mut done = Reconciliation { replayed: self.predictor.replayed() - replayed, reconciled, correction: None };
        self.take_signals();
        if self.watching {
            // A screening's present is its newest state: the way through its tick starts again.
            self.accumulator = 0.0;
        }
        // Copied from the confirmed world, which was restored from it: its bytes are read once.
        if let Some(confirmed) = self.predictor.confirmed() {
            self.timeline.push_copy(confirmed, now);
            self.observe_steps();
        }
        // What the player drives besides glides to where the state puts it.
        let driven: Vec<(EntityId, Vec3)> = self.inhabited_now();
        for (id, at) in driven {
            if let Some(smoother) = self.inhabited.get_mut(&id) {
                smoother.correct(at);
            }
        }
        self.follow_avatar();
        let Some((avatar, position)) = self.avatar_now() else {
            self.avatar.1.reset();
            return Ok(Some(done));
        };
        // Only a prediction rebuilt from the state can have moved the avatar: one the state
        // confirmed stands as it was.
        let tick = self.predictor.predicted().map(Partition::tick);
        if let (Reconciled::Replaced { .. }, Some(previous)) = (&done.reconciled, self.predictor.replaced())
            && Some(previous.tick()) == tick
            && let Some((before, _)) = P::motion(previous.world(), avatar)
            && (before - position).length() > 1e-4
        {
            let disturbance = |w: &World| P::Game::disturbance(w, self.actor);
            let hit = self.present().map(disturbance) != Some(disturbance(previous.world()));
            let cause = if hit { Cause::Disturbance } else { Cause::Misprediction };
            match cause {
                Cause::Disturbance => self.hits += 1,
                Cause::Misprediction => self.corrections += 1,
            }
            done.correction =
                Some(Correction { cause, tick: tick.unwrap_or_default(), predicted: before, now: position });
        }
        self.avatar.1.correct(position);
        Ok(Some(done))
    }

    /// Count the on-screen jumps among `drawn` (each thing observed, where it was drawn this
    /// frame, and whether it is the player's own), `dt` seconds after the last frame: a move
    /// longer than [`Present::FASTEST`] allows in that time (everyone else's at the rate the
    /// timeline plays) and no teleport. Returns the jumps, for a log.
    pub fn observe(&mut self, drawn: &[(EntityId, Vec3, bool)], dt: f64) -> Vec<Jump> {
        let limit = (P::FASTEST * dt as f32).max(0.6);
        let rate = self.timeline.rate().max(1.0) as f32;
        let mut jumps = Vec::new();
        let mut next = BTreeMap::new();
        for &(entity, position, own) in drawn {
            if let Some(&before) = self.drawn.get(&entity) {
                let distance = (position - before).length();
                let limit = if own { limit } else { limit * rate };
                if distance > limit && distance <= TELEPORT_DISTANCE {
                    jumps.push(Jump { entity, own, distance });
                    if own {
                        self.jumps.0 += 1;
                    } else {
                        self.jumps.1 += 1;
                    }
                }
            }
            next.insert(entity, position);
        }
        self.drawn = next;
        jumps
    }

    /// Forget where things were drawn (a camera cut: what moved across it is no jump).
    pub fn forget_drawn(&mut self) {
        self.drawn.clear();
    }

    /// Hand the history what the predictor showed and withdrew since the last call.
    fn take_signals(&mut self) {
        let withdrawn = self.predictor.take_withdrawn();
        self.history.withdraw(&withdrawn);
        self.history.take(self.predictor.take_signals());
    }

    /// Release what happened whose moment came on the clock it is shown on.
    fn release(&mut self) {
        let frame = self.frame();
        let due: Vec<SignalKey> =
            self.history.waiting().filter(|s| s.key.tick as f64 <= frame.signal_tick(s)).map(|s| s.key).collect();
        drop(frame);
        self.history.release_keys(&due);
    }

    fn observe_steps(&mut self) {
        self.steps.observe(&self.timeline, P::stepped);
    }

    /// The avatar in the present, and where it is.
    fn avatar_now(&self) -> Option<(EntityId, Vec3)> {
        let world = self.present()?;
        let avatar = P::avatar(world, self.actor)?;
        P::motion(world, avatar).map(|(at, _)| (avatar, at))
    }

    /// The bodies driven besides the avatar in the present, and where each is.
    fn inhabited_now(&self) -> Vec<(EntityId, Vec3)> {
        let Some(world) = self.present() else { return Vec::new() };
        P::inhabited(world, self.actor)
            .into_iter()
            .filter_map(|id| P::motion(world, id).map(|(at, _)| (id, at)))
            .collect()
    }

    /// After a local tick or a state: which body the avatar is now. Another one than before (a
    /// switch from body to body), it starts over where it stands rather than gliding there, and
    /// is said switched.
    fn follow_avatar(&mut self) {
        let now = self.avatar_now();
        let id = now.map_or(EntityId::NONE, |(e, _)| e);
        let was = std::mem::replace(&mut self.avatar.0, id);
        if was == id {
            return;
        }
        self.avatar.1.reset();
        if let Some((_, at)) = now {
            self.avatar.1.step(at);
        }
        self.switched |= was != EntityId::NONE && id != EntityId::NONE;
    }

    /// A local tick ran (`moved`: the game's time moved in it): step the avatar's smoothing and
    /// each driven body's; a body driven now for the first time starts where it stands, one no
    /// longer driven is let go.
    fn step_own(&mut self, moved: bool) {
        if moved && let Some((_, at)) = self.avatar_now() {
            self.avatar.1.step(at);
        }
        let driven = self.inhabited_now();
        self.inhabited.retain(|id, _| driven.iter().any(|(e, _)| e == id));
        for (id, at) in driven {
            match self.inhabited.get_mut(&id) {
                Some(smoother) if moved => smoother.step(at),
                Some(_) => {}
                None => {
                    let mut smoother = Smoother::default();
                    smoother.step(at);
                    self.inhabited.insert(id, smoother);
                }
            }
        }
    }
}

thread_local! {
    /// A world with nothing in it, for a frame before any state came.
    static EMPTY: std::cell::OnceCell<&'static World> = const { std::cell::OnceCell::new() };
}

fn empty() -> &'static World {
    Box::leak(Box::new(World::new(std::sync::Arc::new(integra_kernel::Schema::builder().build()))))
}
