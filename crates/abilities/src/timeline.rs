//! A move as it plays: one actor's [`Timeline`], plain data a host keeps in its own state, and
//! the pure steps that run it ([`Timeline::begin`], [`Timeline::advance`], [`Timeline::press`]).
//!
//! **Facts, not countdowns.** A timeline stores which move it plays, which phase it is in, the
//! tick the move began and the tick the phase did, and the phase's length as it was resolved
//! when it began: whoever reads it (a client drawing the blow, a test) knows where the move is
//! from those, and from nothing it would have to work out again. Ticks are the host's clock (one
//! that stands still when its world does), passed in as `now`.
//!
//! **One tick, one step.** The host calls [`Timeline::advance`] once a tick, as its own system
//! runs. A phase of `n` ticks entered on tick `e` lasts ticks `e..e + n`: on its last tick
//! (`e + n - 1`) what lies at its end fires and the next phase is entered on the tick after. A
//! phase of no ticks passes as it is entered, what is in it firing then. A held phase (a
//! [`crate::Charge`]) lasts while its input is held ([`Timeline::hold`]), counting its charge, and
//! is let go once it is no longer held and has charged its least, or has been held its longest.
//! Whatever began a move this tick (a press, before the host's system runs) has its first tick
//! counted by that tick's step.
//!
//! **Input.** A press while the actor is busy ([`Timeline::press`]) is begun at once when its
//! move is over or its cancel has come ([`Press::Begin`]), kept for when it has
//! ([`Press::Kept`], taken by [`Timeline::take`]), not kept ([`Press::Lost`]), or not kept and
//! none kept after it until the actor is free ([`Press::Forfeit`]), as the move's
//! [`crate::Buffer`] says. A string goes on past a move's landing for the moveset's `link`: a
//! press in that time follows the move ([`Timeline::next`]), a press after it opens a new one.
//!
//! **A host's own phases.** A host whose phases end when it decides (a creature's attack in the
//! air until it lands, a string of beats) keeps the same timeline as their clock: it restarts it
//! as each phase begins, from wherever that comes ([`Timeline::restart`]: its own step, a blow
//! struck before or after it), its step counts it ([`Timeline::count_from`]), and whoever reads it
//! knows how far in the phase is from the stored facts ([`Timeline::ran`]); one that is over
//! stands still ([`Timeline::halt`]).
//!
//! **Hits.** What a step reports ([`Step`]) names the hit windows open on its tick (each victim is
//! struck once a window's group: [`Struck`]) and the cues that fell on it; what they do is the
//! host's.

use bytemuck::{Pod, Zeroable};
use integra_kernel::EntityId;
use serde::{Deserialize, Serialize};

use crate::moves::{Anchor, Move, MoveId, Moveset, Tempo};

/// One actor's move as it plays (see the module docs). Zeroed: nothing played yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Timeline {
    /// The tick its move began.
    pub started: u64,
    /// The tick its phase began.
    pub entered: u64,
    /// The tick its string lapses on: until then a press follows its move ([`Timeline::next`]);
    /// 0, none going.
    pub link: u64,
    /// No move begins before this tick (held back: a recoil).
    pub until: u64,
    /// Its phase's length in ticks, as resolved when it began (0 for a held one).
    pub length: u32,
    /// Ticks its held phase has charged (what the host began it with counted in); a host's phase
    /// standing still: what it had run ([`Timeline::halt`]).
    pub charge: u32,
    /// Every beginning, counted (wrapping): a move begun, switched into, or a charge let go. A
    /// new count is a new beginning, for whoever shows it.
    pub count: u32,
    /// Its move plus one (0: none ever).
    pub action: u16,
    /// Its phase; its move's phase count once the move is over.
    pub phase: u8,
    /// [`Timeline::OVER`], [`Timeline::HELD`], [`Timeline::FORFEIT`], [`Timeline::PENDING`],
    /// [`Timeline::RUNNING`].
    pub flags: u8,
    /// A press kept for when the next move may begin ([`Press::Kept`]): the host's input, plus one
    /// (0: none).
    pub buffered: u16,
    /// The moveset's input that began its move, plus one.
    pub input: u16,
    /// The tags it carries now: its move's and its phase's while one plays (none once it is over),
    /// so whoever reads it knows them without the moveset.
    pub tags: u32,
}

/// What a press comes to while the actor is busy ([`Timeline::press`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// Its move may begin now.
    Begin,
    /// Kept, to begin the moment its move may ([`Timeline::take`]).
    Kept,
    /// Not kept, and nothing lost by it.
    Lost,
    /// Not kept, and nothing kept until the actor is free.
    Forfeit,
}

/// What one step of a timeline did ([`Timeline::advance`], [`Timeline::begin`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// The hit windows open on this tick, bit `i` for its move's hit `i`.
    pub hits: u32,
    /// The hit windows whose last tick this is.
    pub closed: u32,
    /// The cues that fell on this tick, bit `i` for its move's cue `i`.
    pub cues: u32,
    /// The phase entered, if one was (the last entered, if several passed).
    pub entered: Option<u8>,
    /// Its charge was let go: `Some(true)` charged full.
    pub released: Option<bool>,
    /// Its move is over.
    pub ended: bool,
}

impl Step {
    /// Whether hit `i` of its move is open on this tick.
    pub fn hit(&self, i: usize) -> bool {
        self.hits & (1 << i) != 0
    }
}

impl Timeline {
    /// Its input is still held (cleared once let go: a hold, a charge).
    pub const HELD: u8 = 1;
    /// A press came too soon and is forfeit: nothing is kept until it is free.
    pub const FORFEIT: u8 = 2;
    /// Its move is over (or was broken off).
    pub const OVER: u8 = 4;
    /// Its phase was restarted by its host ([`Timeline::restart`]) and counts from the host's next
    /// step on ([`Timeline::count_from`]).
    pub const PENDING: u8 = 8;
    /// Its host's phase is counting, from `entered` ([`Timeline::ran`]); without it, it stands
    /// still at `charge`.
    pub const RUNNING: u8 = 16;

    /// The move it plays or last played.
    pub fn current(&self) -> Option<MoveId> {
        self.action.checked_sub(1)
    }

    /// Its move and phase while one plays (not over).
    pub fn playing<'s, E>(&self, set: &'s Moveset<E>) -> Option<(&'s Move<E>, u8)> {
        let m = set.get(self.current()?)?;
        ((self.phase as usize) < m.phases.len()).then_some((m, self.phase))
    }

    /// Whether a move plays (begun and not over).
    pub fn busy(&self) -> bool {
        self.action != 0 && self.flags & Timeline::OVER == 0
    }

    /// Whether a move may begin on tick `now`: none plays, and it is not held back.
    pub fn free(&self, now: u64) -> bool {
        !self.busy() && now >= self.until
    }

    /// Whether its string goes on at `now` ([`Timeline::link`]).
    pub fn linked(&self, now: u64) -> bool {
        now < self.link || (integra_kernel::fault!("abilities.string_lasts_extra_tick") && now == self.link)
    }

    /// Whether it carries any of `tags` now.
    pub fn tagged(&self, tags: u32) -> bool {
        self.tags & tags != 0
    }

    /// Ticks left of its phase on tick `now` (none for a held one, or once it is over).
    pub fn left(&self, now: u64) -> u32 {
        if !self.busy() {
            return 0;
        }
        (self.entered + self.length as u64).saturating_sub(now).min(u32::MAX as u64) as u32
    }

    /// Ticks since its move began, on tick `now` (the tick it began: 0).
    pub fn elapsed(&self, now: u64) -> u32 {
        now.saturating_sub(self.started).min(u32::MAX as u64) as u32
    }

    /// Ticks since its phase began, on tick `now`.
    pub fn in_phase(&self, now: u64) -> u32 {
        now.saturating_sub(self.entered).min(u32::MAX as u64) as u32
    }

    /// How far through its phase it is on tick `now` (0..1; a held phase: its charge of `full`).
    pub fn progress(&self, now: u64, full: u32) -> f32 {
        let (done, of) = if self.length == 0 { (self.charge, full) } else { (self.in_phase(now), self.length) };
        if of == 0 { 1.0 } else { (done as f32 / of as f32).min(1.0) }
    }

    /// Ticks until its move is over, on tick `now`: what is left of its phase and every phase
    /// after it as `tempo` plays them (a held phase left as none).
    pub fn remaining<E>(&self, set: &Moveset<E>, tempo: &impl Tempo, now: u64) -> u32 {
        let Some((m, p)) = self.playing(set) else { return 0 };
        let here = (self.entered + self.length as u64).saturating_sub(now) as u32;
        here + (p + 1..m.phases.len() as u8).map(|q| m.length(q, tempo)).sum::<u32>()
    }

    /// The tick, from tick `now` on, its move first carries none of `tags` (its own and its
    /// phases': [`Move::tags_in`]), as `tempo` plays the phases still to come: `now` if it carries
    /// none now or plays none, the tick it is over at the latest ([`Timeline::over_at`]). A held
    /// phase is reckoned held until its charge is full ([`crate::Charge::full`]) and let go then,
    /// as far as anyone can know before it is let go. What a host tells whoever shows a move (the
    /// tick its blow lands, the tick its actor is free) without working its phases out again.
    pub fn until<E>(&self, set: &Moveset<E>, tempo: &impl Tempo, now: u64, tags: u32) -> u64 {
        self.reckon(set, tempo, now, |t| t & tags == 0)
    }

    /// The tick, from tick `now` on, its move is over (`now` if none plays), reckoned as
    /// [`Timeline::until`] reckons it.
    pub fn over_at<E>(&self, set: &Moveset<E>, tempo: &impl Tempo, now: u64) -> u64 {
        self.reckon(set, tempo, now, |_| false)
    }

    /// The tick its first phase from the one it is in on that `past` says of its tags begins, its
    /// move's end at the latest (see [`Timeline::until`]).
    fn reckon<E>(&self, set: &Moveset<E>, tempo: &impl Tempo, now: u64, past: impl Fn(u32) -> bool) -> u64 {
        let Some((m, p)) = self.playing(set) else { return now };
        let charge = |q: u8| m.charge.filter(|c| c.phase == q).map(|c| c.full.of(tempo));
        let mut at = now;
        for q in p..m.phases.len() as u8 {
            if past(m.tags_in(q)) {
                return at;
            }
            at = match (q == p, charge(q)) {
                (true, Some(full)) => now + u64::from(full.saturating_sub(self.charge)),
                (true, None) => (self.entered + u64::from(self.length)).max(now),
                (false, Some(full)) => at + u64::from(full),
                (false, None) => at + u64::from(m.length(q, tempo)),
            };
        }
        at
    }

    /// The tick `anchor` of its move falls on, if it is in its phase or one before it (one before
    /// it: on or before now).
    fn tick_of<E>(&self, m: &Move<E>, anchor: &Anchor, tempo: &impl Tempo) -> Option<u64> {
        if anchor.phase > self.phase {
            return None;
        }
        if anchor.phase < self.phase {
            return Some(0);
        }
        let length = if self.length == 0 { m.length(self.phase, tempo) } else { self.length };
        Some(self.entered + anchor.offset(length, tempo) as u64)
    }

    /// Begin move `id` of `set` on tick `now`, pressed by the host's `input`, its first phase
    /// `length` ticks long (as the host resolves it: usually [`Move::length`]; ignored for a held
    /// one). Whatever its first phases of no ticks hold fires now, in the step returned.
    pub fn begin<E>(&mut self, set: &Moveset<E>, tempo: &impl Tempo, id: MoveId, input: u16, now: u64, length: u32) -> Step {
        *self = Timeline {
            started: now,
            entered: now,
            link: 0,
            until: self.until,
            length: 0,
            charge: 0,
            count: self.count.wrapping_add(1),
            action: id + 1,
            phase: 0,
            flags: Timeline::HELD,
            buffered: 0,
            input: input.wrapping_add(1),
            tags: 0,
        };
        let mut step = Step::default();
        self.enter(set, tempo, 0, now, Some(length), &mut step);
        step
    }

    /// Turn into move `id` of `set` on tick `now` (a hold: [`Timeline::holding`]), its first phase
    /// held or as long as `tempo` plays it, charged `charge` already; its input still held.
    pub fn switch<E>(&mut self, set: &Moveset<E>, tempo: &impl Tempo, id: MoveId, now: u64, charge: u32) -> Step {
        let input = self.input.wrapping_sub(1);
        let length = set.get(id).map_or(0, |m| m.length(0, tempo));
        let step = self.begin(set, tempo, id, input, now, length);
        self.charge = charge;
        step
    }

    /// Enter phase `phase` of its move on tick `at` (`length` the host's for it, else as `tempo`
    /// plays it), passing phases of no ticks as they are entered.
    fn enter<E>(&mut self, set: &Moveset<E>, tempo: &impl Tempo, phase: u8, at: u64, length: Option<u32>, step: &mut Step) {
        let Some(m) = self.current().and_then(|id| set.get(id)) else { return };
        let mut length = length;
        let mut phase = phase;
        loop {
            self.phase = phase;
            self.entered = at;
            step.entered = Some(phase);
            if phase as usize >= m.phases.len() {
                self.length = 0;
                self.tags = 0;
                self.flags = (self.flags & !Timeline::FORFEIT) | Timeline::OVER;
                step.ended = true;
                return;
            }
            self.tags = m.tags_in(phase);
            let held = m.phases[phase as usize].held;
            self.length = if held { 0 } else { length.take().unwrap_or_else(|| m.length(phase, tempo)) };
            if held || self.length > 0 {
                return;
            }
            // A phase of no ticks: what is in it fires as it is entered.
            self.fire(set, m, tempo, at, step);
            phase += 1;
        }
    }

    /// Fire what falls on tick `now` in its phase into `step`: the hit windows open on it (and
    /// those whose last tick it is), the cues on it. A phase of no ticks has everything in it on
    /// the tick it is entered.
    fn fire<E>(&mut self, set: &Moveset<E>, m: &Move<E>, tempo: &impl Tempo, now: u64, step: &mut Step) {
        let here = (self.phase, self.in_phase(now));
        let at = |a: &Anchor| (a.phase, if a.phase == self.phase { a.offset(self.length, tempo) } else { 0 });
        for (i, h) in m.hits.iter().enumerate() {
            let (from, to) = (at(&h.at), at(&h.until.unwrap_or(h.at)));
            if from <= here && here <= to {
                step.hits |= 1 << i;
                if to == here {
                    step.closed |= 1 << i;
                    // A string goes on past its move's landing for its link.
                    if !m.ends() {
                        self.link = now + 1 + set.link.of(tempo) as u64;
                    }
                }
            }
        }
        for (i, c) in m.cues.iter().enumerate() {
            if at(&c.at) == here {
                step.cues |= 1 << i;
            }
        }
    }

    /// Whether the input that began its move is still `held` (once let go, it stays let go).
    pub fn hold(&mut self, held: bool) {
        if !held {
            self.flags &= !Timeline::HELD;
        }
    }

    /// Whether its input is still held.
    pub fn held(&self) -> bool {
        self.flags & Timeline::HELD != 0
    }

    /// The move its move turns into on tick `now`, held ([`crate::Hold`]): its input still held,
    /// in the hold's phase (one written for none: whichever, and once its move is over too, nothing
    /// begun since), `after` ticks since it began (this tick counted).
    pub fn holding<E>(&self, set: &Moveset<E>, tempo: &impl Tempo, now: u64) -> Option<MoveId> {
        let m = self.current().and_then(|id| set.get(id))?;
        if !self.held() {
            return None;
        }
        let input = self.input.checked_sub(1)?;
        let over = self.phase as usize >= m.phases.len();
        let here = |phase: Option<u8>| phase.is_none_or(|p| !over && p == self.phase);
        m.holds
            .iter()
            .find(|h| h.input as u16 == input && here(h.phase) && self.elapsed(now) + 1 >= h.after.of(tempo))
            .map(|h| h.to)
    }

    /// One tick of its move, tick `now` (see the module docs): what fired, what it entered.
    pub fn advance<E>(&mut self, set: &Moveset<E>, tempo: &impl Tempo, now: u64) -> Step {
        let mut step = Step::default();
        let Some((m, p)) = self.playing(set) else { return step };
        if let Some(c) = m.charge.filter(|c| c.phase == p) {
            self.charge = self.charge.saturating_add(1);
            let full = c.full.of(tempo);
            let let_go = !self.held() && self.charge >= c.least.of(tempo);
            if let_go || self.charge >= full.saturating_add(c.keep.of(tempo)) {
                step.released = Some(self.charge >= full);
                self.count = self.count.wrapping_add(1);
                self.enter(set, tempo, p + 1, now + 1, None, &mut step);
            }
            return step;
        }
        self.fire(set, m, tempo, now, &mut step);
        if now + 1 >= self.entered + self.length as u64 {
            self.enter(set, tempo, p + 1, now + 1, None, &mut step);
        }
        step
    }

    /// Whether its string's next move may begin on tick `now`, before its move is over: past its
    /// move's cancel, its string going on.
    pub fn cancellable<E>(&self, set: &Moveset<E>, tempo: &impl Tempo, now: u64) -> bool {
        let Some((m, _)) = self.playing(set) else { return false };
        let Some(cancel) = m.cancel.filter(|_| !m.ends() && self.linked(now)) else { return false };
        self.tick_of(m, &cancel, tempo).is_some_and(|at| now >= at)
    }

    /// The move input `input` swings on tick `now`: its move's next while its string goes on,
    /// else the input's opener.
    pub fn next<E>(&self, set: &Moveset<E>, input: u8, now: u64) -> Option<MoveId> {
        let last = self.current().and_then(|id| set.get(id)).filter(|m| !m.ends() && self.linked(now));
        last.and_then(|m| m.next(input)).or_else(|| set.opener(input))
    }

    /// What a press on tick `now` comes to (see [`Press`] and [`crate::Buffer`]).
    pub fn press<E>(&self, set: &Moveset<E>, tempo: &impl Tempo, now: u64) -> Press {
        if self.free(now) || self.cancellable(set, tempo, now) {
            return Press::Begin;
        }
        let (buffer, near, going) = match self.playing(set) {
            // Held back, its move over: near once the hold-off nearly has.
            None => {
                let b = self.current().and_then(|id| set.get(id)).map(|m| m.buffer).unwrap_or_default();
                (b, self.until.saturating_sub(now) <= b.near as u64, false)
            }
            Some((m, p)) => {
                let last = p as usize + 1 == m.phases.len() && !m.phases[p as usize].held;
                let near = last && self.remaining(set, tempo, now) <= m.buffer.near;
                let going = !m.ends()
                    && m.buffer.from.and_then(|a| self.tick_of(m, &a, tempo)).is_some_and(|at| now >= at);
                (m.buffer, near, going)
            }
        };
        if buffer.forfeit {
            return if near && self.flags & Timeline::FORFEIT == 0 { Press::Kept } else { Press::Forfeit };
        }
        if going || near { Press::Kept } else { Press::Lost }
    }

    /// Keep `input` (the host's) for when its next move may begin, or forfeit as `press` says.
    pub fn keep(&mut self, press: Press, input: u16) {
        match press {
            Press::Kept => self.buffered = input.wrapping_add(1),
            Press::Forfeit => {
                self.buffered = 0;
                self.flags |= Timeline::FORFEIT;
            }
            Press::Begin | Press::Lost => {}
        }
    }

    /// Whether a press is kept.
    pub fn keeping(&self) -> bool {
        self.buffered != 0
    }

    /// The press kept, now that its move may begin on tick `now`, given up as it is taken.
    pub fn take<E>(&mut self, set: &Moveset<E>, tempo: &impl Tempo, now: u64) -> Option<u16> {
        if self.buffered == 0 || !(self.free(now) || self.cancellable(set, tempo, now)) {
            return None;
        }
        let input = self.buffered - 1;
        self.buffered = 0;
        Some(input)
    }

    /// Restart its phase, `length` ticks long, counted from its host's next step
    /// ([`Timeline::count_from`]): for a host that runs its own phases and ends them when it
    /// decides (a creature's attack in the air until it lands, a string of beats), wherever the
    /// restart comes from (its own step, a blow struck by someone else before or after it).
    pub fn restart(&mut self, length: u32) {
        self.length = length;
        self.charge = 0;
        self.flags = (self.flags & !Timeline::RUNNING) | Timeline::PENDING;
    }

    /// Its host's step on tick `now`: a phase restarted since counts this tick as its first.
    pub fn count_from(&mut self, now: u64) {
        if self.flags & Timeline::PENDING != 0 {
            self.flags = (self.flags & !Timeline::PENDING) | Timeline::RUNNING;
            self.entered = now;
        }
    }

    /// Ticks its host's steps have run of its phase as of tick `now`, between steps: none while a
    /// restart waits for its first ([`Timeline::count_from`]), what it had run while it stands still
    /// ([`Timeline::halt`]; zeroed: none). Within its host's step on tick `t`, once counted, it has
    /// run `ran(t + 1)`.
    pub fn ran(&self, now: u64) -> u32 {
        if self.flags & Timeline::RUNNING == 0 {
            return self.charge;
        }
        now.saturating_sub(self.entered).min(u32::MAX as u64) as u32
    }

    /// Set what it has run of its phase as of tick `now` (between steps) to `ran`, running on from
    /// there: a host holding its phase back (a stun keeping a stagger from running out).
    pub fn set_ran(&mut self, now: u64, ran: u32) {
        self.flags = (self.flags & !Timeline::PENDING) | Timeline::RUNNING;
        self.entered = now.saturating_sub(ran as u64);
    }

    /// Stand still from tick `now` on at what it had run by then (its host's phase is over, or
    /// does not run), until it is restarted.
    pub fn halt(&mut self, now: u64) {
        self.charge = self.ran(now);
        self.flags &= !(Timeline::RUNNING | Timeline::PENDING);
    }

    /// Break it off on tick `now`: its move falls to nothing (over, its string too, nothing kept)
    /// and nothing begins for `hold_off` ticks more.
    pub fn stop<E>(&mut self, set: &Moveset<E>, now: u64, hold_off: u32) {
        self.phase = self.current().and_then(|id| set.get(id)).map_or(0, |m| m.phases.len() as u8);
        self.entered = now;
        self.length = 0;
        self.link = if integra_kernel::fault!("abilities.stop_keeps_string") { self.link } else { 0 };
        self.buffered = 0;
        self.tags = 0;
        self.flags = Timeline::OVER;
        self.until = if hold_off > 0 { now + 1 + hold_off as u64 } else { 0 };
    }
}

/// Who a move's hits have struck: each victim once per hit group, for as long as the move plays
/// (a sweeping blade open for several ticks strikes each body once). Plain data, kept beside a
/// [`Timeline`]; [`Struck::clear`] it as a move begins.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Struck {
    pub ids: [EntityId; Struck::CAPACITY],
    /// Each victim's hit group, as a bit.
    pub groups: [u8; Struck::CAPACITY],
    pub len: u32,
    pub _pad: u32,
}

impl Struck {
    /// The most victims kept: past it, nobody more is struck by the move.
    pub const CAPACITY: usize = 8;
    /// How many hit groups it tells apart ([`Moveset::check`] refuses more).
    pub const GROUPS: u8 = 8;

    pub fn clear(&mut self) {
        *self = Struck::default();
    }

    /// Whether `victim` may be struck by hit group `group` (0..8) now, noting that it is: false if
    /// it already was, or there is no room left to remember it.
    pub fn first(&mut self, group: u8, victim: EntityId) -> bool {
        let bit = 1u8 << (group & 7);
        let len = self.len as usize;
        if let Some(i) = self.ids[..len].iter().position(|&e| e == victim) {
            if self.groups[i] & bit != 0 || integra_kernel::fault!("abilities.struck_once_across_groups") {
                return false;
            }
            self.groups[i] |= bit;
            return true;
        }
        if len >= Struck::CAPACITY {
            return false;
        }
        self.ids[len] = victim;
        self.groups[len] = bit;
        self.len += 1;
        true
    }

    /// Whether `victim` has been struck by hit group `group`.
    pub fn has(&self, group: u8, victim: EntityId) -> bool {
        let len = self.len as usize;
        self.ids[..len].iter().zip(&self.groups[..len]).any(|(&e, &g)| e == victim && g & (1 << (group & 7)) != 0)
    }
}
