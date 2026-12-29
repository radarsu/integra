//! Masked action playback over locomotion. Shared clips/configuration live in [`ActionSet`];
//! [`ActionLayer`] holds fixed-size per-figure state. Interruptions fade the currently blended
//! sample into the replacement, avoiding a return-to-idle pop.
//!
//! **A switch keeps its momentum** ("dead blending"). A pose frozen at the switch has no
//! velocity, so a chain of blows would stop dead and start again at every join. Instead the pose
//! being replaced is recorded with the velocity it had (per bone an angular velocity, and the
//! root's; read from the clip being replaced at the moment it is replaced, no history kept), and
//! during the fade it coasts on along that velocity, which dies away exponentially
//! ([`COAST_TIME`]), so it travels a bounded way ([`COAST_ANGLE`], [`COAST_ROOT`] at the very
//! most). The fade's weight is eased at both ends, so nothing steps in velocity where it starts
//! or where it ends; once it is over the pose is the new action's alone.
//!
//! **Priority guards a one-shot until its follow-through.** A one-shot is interrupted by one of
//! the same priority or higher at any time; one of lower priority takes over only once the
//! playing one is past its clip's [`FOLLOW`] event (it only recovers from there), so pressing on
//! never skips the next action's animation behind a long recovery. A clip without the event is
//! guarded to its end, never through the blend-out that follows it: what has played out only fades.
//!
//! **A one-shot may be cut** ([`ActionLayer::cut`]: what it showed was called off, a cast broken
//! before it let go): it stops where it is, nothing of it left to play, and what it had reached
//! fades out over its action's blend-out, coasting as any replaced pose does.
//!
//! **A one-shot may be released** ([`ActionLayer::release`]: what had the figure play it has let the
//! figure go): it plays on to its end, but guards nothing more, so what the figure does of its own is
//! seen at once, however near its end the clip was.
//!
//! **Below the spine it may yield to the gait**: moving ([`ActionSpec::moving_lower`]) and in
//! the air ([`ActionSpec::aloft_lower`]: a blow swung in a jump cuts with the arms while the legs
//! keep the jump's pose, never the footwork it was authored to stand on).
use super::{
    Clip, Sample,
    humanoid::{self, BONE_COUNT},
};
use crate::math::{Quat, V3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How fast a replaced pose's velocity dies away, seconds (its time constant): coasting at `v`
/// it travels `v × COAST_TIME` in all.
pub const COAST_TIME: f32 = 0.07;
/// The furthest a replaced pose's bone may coast, radians, however fast it was turning.
pub const COAST_ANGLE: f32 = 0.5;
/// The furthest a replaced pose's root may coast, leg lengths.
pub const COAST_ROOT: f32 = 0.15;
/// A replaced playback's velocity is measured over this long before the switch, real seconds
/// (less for one younger than that).
const VELOCITY_STEP: f32 = 1.0 / 60.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActionSpec {
    pub clip: String,
    pub blend_in: f32,
    pub blend_out: f32,
    pub rate: f32,
    pub priority: u8,
    /// Default weight for unspecified bones; 1 for full-body, 0 for an explicit mask.
    pub weight: f32,
    pub mask: BTreeMap<String, f32>,
    /// While moving: multiply weights below the spine (hips, legs, root) by this.
    /// Hip rotation released to gait is compensated at the spine, preserving the action torso.
    pub moving_lower: f32,
    /// In the air: multiply weights below the spine by this (1: the action's own legs, as an
    /// action authored for the air has; 0: the gait's air pose, as a blow swung in a jump wants).
    pub aloft_lower: f32,
}
impl Default for ActionSpec {
    fn default() -> Self {
        Self {
            clip: String::new(),
            blend_in: 0.045,
            blend_out: 0.14,
            rate: 1.0,
            priority: 10,
            weight: 1.0,
            mask: BTreeMap::new(),
            moving_lower: 0.0,
            aloft_lower: 1.0,
        }
    }
}
/// The bone whose weight each hand's fingers (left, right) are blended by.
const FINGERS: [usize; 2] = [humanoid::bone::FINGERS_L, humanoid::bone::FINGERS_R];

/// The clip event a one-shot's follow-through begins at: past it, an action of any priority
/// may take over ([`ActionLayer::play`]).
pub const FOLLOW: &str = "follow";

#[derive(Clone, Debug)]
pub struct Action {
    pub name: String,
    pub clip: Clip,
    pub spec: ActionSpec,
    pub mask: [f32; BONE_COUNT],
}
#[derive(Clone, Debug, Default)]
pub struct ActionSet {
    pub actions: Vec<Action>,
}
impl ActionSet {
    /// A JSON object mapping names to specs, every clip read ([`ActionSet::specs`]).
    pub fn load(path: &str, files: &impl crate::Files) -> Result<Self, String> {
        let specs = Self::specs(path, files)?;
        let mut set = Self { actions: Vec::with_capacity(specs.len()) };
        for (name, spec) in specs {
            let text = files.read(&spec.clip).ok_or_else(|| format!("missing clip {}", spec.clip))?;
            let clip = Clip::parse_any(&text)?;
            set.add(name, clip, spec)?;
        }
        Ok(set)
    }
    /// The specs of the set's file `path` (a JSON object mapping names to specs), by name, each
    /// `clip` written relative to that file (just as gait styles) and given here as a path `files`
    /// reads: what [`ActionSet::load`] reads every clip by, and what a set whose clips come later
    /// (fetched when first needed) joins each by ([`ActionSet::add`]).
    pub fn specs(path: &str, files: &impl crate::Files) -> Result<BTreeMap<String, ActionSpec>, String> {
        let text = files.read(path).ok_or_else(|| format!("missing actions {path}"))?;
        let mut specs: BTreeMap<String, ActionSpec> = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if let Some((parent, _)) = path.rsplit_once('/') {
            for spec in specs.values_mut() {
                spec.clip = format!("{parent}/{}", spec.clip);
            }
        }
        Ok(specs)
    }
    /// Add action `name`, playing `clip` as `spec` tunes it (its `clip` path is not read): how a
    /// clip had later than the set (fetched when first needed) joins it. Returns its index, which
    /// stays its own: actions are only ever added.
    pub fn add(&mut self, name: String, clip: Clip, spec: ActionSpec) -> Result<usize, String> {
        if !spec.rate.is_finite()
            || spec.rate <= 0.0
            || !spec.blend_in.is_finite()
            || spec.blend_in < 0.0
            || !spec.blend_out.is_finite()
            || spec.blend_out < 0.0
            || !(0.0..=1.0).contains(&spec.weight)
            || !(0.0..=1.0).contains(&spec.moving_lower)
            || !(0.0..=1.0).contains(&spec.aloft_lower)
        {
            return Err(format!("{name}: invalid action tuning"));
        }
        let mut mask = [spec.weight; BONE_COUNT];
        for (bone, weight) in &spec.mask {
            let i = humanoid::index(bone).ok_or_else(|| format!("{name}: unknown mask bone {bone}"))?;
            if !(0.0..=1.0).contains(weight) {
                return Err(format!("{name}: invalid mask weight"));
            }
            mask[i] = *weight;
        }
        self.actions.push(Action { name, clip, spec, mask });
        Ok(self.actions.len() - 1)
    }
    pub fn index(&self, name: &str) -> Option<usize> {
        self.actions.iter().position(|a| a.name == name)
    }
}
/// A one-shot fitted to a span of time it must fill exactly: its clip goes from `from` (clip
/// seconds: 0 for one just begun, else where a playing one is re-timed from: [`ActionLayer::refit`])
/// to `mark` (its contact frame) `at` seconds after it starts, and to its end `end` seconds after,
/// running evenly before the mark and evenly after it (each part at whatever pace gets it there).
/// `mark` 0 and `at` 0: the whole clip evenly over `end`. Its blend-out comes after `end`, at the
/// action's own rate.
///
/// **One with a `hold` lingers** (clip seconds, at or before `mark`: its wind-up's coiled pose)
/// where the mark is further off than its own pace takes to get there (an approach: a plunge's
/// fall, a reel's pull, a dive): it plays at its own pace to `hold` (from where it is, if that is
/// past it), creeps on from there at [`CREEP`] of its pace (never further than [`CREEP_REACH`] of
/// the way on to the mark, however long it waits), and goes on at its own pace into the mark, so
/// the strike always looks as fast as it was authored. Given no longer than its own pace needs, it
/// runs evenly, as one without.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub from: f32,
    pub hold: Option<f32>,
    pub mark: f32,
    pub at: f32,
    pub end: f32,
}

/// How fast a fitted clip lingering at its `hold` creeps on from it (a share of its own pace).
pub const CREEP: f32 = 0.12;
/// How far a fitted clip lingering at its `hold` creeps on at the most: this share of the way from
/// its `hold` to its mark.
pub const CREEP_REACH: f32 = 0.25;

impl Fit {
    /// The clip time `age` seconds after it starts, for a clip `duration` seconds long played at
    /// `rate` (its own pace: where it lingers, and past its end).
    pub fn clip_time(&self, age: f32, duration: f32, rate: f32) -> f32 {
        let end = if self.end.is_finite() { self.end.max(1e-4) } else { duration };
        let at = if self.at.is_finite() { self.at.clamp(0.0, end) } else { 0.0 };
        let mark = if self.mark.is_finite() { self.mark.clamp(0.0, duration) } else { 0.0 };
        if age >= end {
            duration + (age - end) * rate
        } else if age < at {
            let from = if self.from.is_finite() { self.from.clamp(0.0, mark) } else { 0.0 };
            match self.linger(from, mark, at, rate) {
                Some(l) => l.clip_time(age, from, rate),
                None => from + age / at * (mark - from),
            }
        } else if end > at {
            mark + (age - at) / (end - at) * (duration - mark)
        } else {
            duration
        }
    }

    /// How it lingers on its way from `from` to `mark` in `at` seconds at its own pace `rate`
    /// (see [`Fit`]): none without a `hold`, or with no more time than its own pace needs.
    fn linger(&self, from: f32, mark: f32, at: f32, rate: f32) -> Option<Linger> {
        let hold = self.hold.filter(|h| h.is_finite())?.clamp(0.0, mark);
        if !(rate.is_finite() && rate > 0.0) || at * rate <= mark - from + 1e-5 {
            return None;
        }
        // Where it lingers (where it is, past its hold), and when it gets there.
        let start = hold.max(from);
        let reached = (start - from) / rate;
        let reach = (hold + CREEP_REACH * (mark - hold)).max(start);
        // From there to the mark: seconds, and clip seconds.
        let (span, left) = (at - reached, mark - start);
        // Creeping at its creep's pace for as long as that leaves its own pace into the mark...
        let pace = CREEP * rate;
        let mut lingers = (rate * span - left) / (rate - pace);
        let mut crept = pace * lingers;
        // ...unless that creeps past its reach: then as far as that, the slower.
        if start + crept > reach {
            crept = reach - start;
            lingers = span - (left - crept) / rate;
        }
        Some(Linger { start, reached, lingers, crept })
    }
}

/// A fitted clip's linger at its hold ([`Fit::linger`]): where (clip seconds), reached how long
/// after it starts (seconds), for how long, and how far it creeps on meanwhile (clip seconds).
#[derive(Clone, Copy, Debug)]
struct Linger {
    start: f32,
    reached: f32,
    lingers: f32,
    crept: f32,
}

impl Linger {
    /// The clip time `age` seconds after a clip fitted from `from` at its own pace `rate` starts,
    /// before its mark.
    fn clip_time(&self, age: f32, from: f32, rate: f32) -> f32 {
        if age < self.reached {
            from + age * rate
        } else if age < self.reached + self.lingers {
            self.start + self.crept * (age - self.reached) / self.lingers
        } else {
            self.start + self.crept + (age - self.reached - self.lingers) * rate
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Playback {
    id: usize,
    time: f32,
    age: f32,
    previous: f32,
    /// Fitted to a span ([`ActionLayer::play_fitted`]), or at the action's own rate.
    fit: Option<Fit>,
    /// Let go of its slot ([`ActionLayer::release`]): it plays on, guarding nothing.
    released: bool,
}
impl Playback {
    fn new(id: usize, fit: Option<Fit>) -> Self {
        Self { id, time: 0.0, age: 0.0, previous: -f32::EPSILON, fit, released: false }
    }
    /// On by `dt`, `event` told every event of its clip crossed.
    fn step(&mut self, action: &Action, dt: f32, event: &mut impl FnMut(&str)) {
        self.age += dt;
        self.time = match self.fit {
            Some(fit) => fit.clip_time(self.age, action.clip.duration(), action.spec.rate),
            None => self.time + dt * action.spec.rate,
        };
        for (name, t) in &action.clip.events {
            if action.clip.looping {
                let d = action.clip.duration();
                let first = ((self.previous - *t) / d).floor() as i64 + 1;
                let last = ((self.time - *t) / d).floor() as i64;
                for _ in first.max(0)..=last {
                    event(name);
                }
            } else if *t > self.previous && *t <= self.time {
                event(name);
            }
        }
        self.previous = self.time;
    }
}
/// A pose, and how much of each bone it owns (a caller of [`ActionLayer::apply`] keeps one for it to
/// work in).
#[derive(Clone, Debug)]
pub struct Weighted {
    sample: Sample,
    weights: [f32; BONE_COUNT],
}
impl Default for Weighted {
    fn default() -> Self {
        Self { sample: Sample::default(), weights: [0.0; BONE_COUNT] }
    }
}
impl Weighted {
    /// Lay it over `sample` (the gait's, or what an action below it made of that).
    fn lay_over(&self, sample: &mut Sample) {
        // Releasing hips to the running gait must not add its forward lean to an
        // already-leaning punch. Transfer the missing action hip rotation into the
        // spine, in proportion to the difference in ownership. Equal weights keep
        // ordinary local-space blending, including full-body fades.
        let spine = humanoid::bone::SPINE;
        let own = &self.sample;
        let ownership = self.weights[spine];
        let transfer = if ownership > 0.0 { (ownership - self.weights[0]).max(0.0) / ownership } else { 0.0 };
        let spine_target = own.rotations[spine]
            .nlerp(sample.rotations[0].conjugate() * own.rotations[0] * own.rotations[spine], transfer);
        let turned = sample.rotations.iter_mut().zip(&own.rotations).zip(&self.weights);
        for (i, ((rotation, target), weight)) in turned.enumerate() {
            *rotation = rotation.nlerp(if i == spine { spine_target } else { *target }, *weight);
        }
        sample.root = sample.root.lerp(own.root, self.weights[0]);
        for f in 0..2 {
            sample.contact[f] += (own.contact[f] - sample.contact[f]) * self.weights[humanoid::bone::THIGH_L + f * 4];
        }
        for (h, fingers) in FINGERS.into_iter().enumerate() {
            sample.hands[h] = sample.hands[h].blend(own.hands[h], self.weights[fingers]);
        }
    }
}
/// A pose being faded out, and the velocity it left with.
#[derive(Clone, Debug)]
struct Outgoing {
    pose: Weighted,
    /// Per bone, its angular velocity when it was replaced: a rotation vector in the bone's own
    /// space, radians per real second, no faster than coasts [`COAST_ANGLE`].
    spin: [V3; BONE_COUNT],
    /// The root offset's velocity then, leg lengths per real second, no faster than coasts
    /// [`COAST_ROOT`].
    drift: V3,
}
impl Default for Outgoing {
    fn default() -> Self {
        Self { pose: Weighted::default(), spin: [V3::ZERO; BONE_COUNT], drift: V3::ZERO }
    }
}
impl Outgoing {
    /// `pose`, leaving as `replaced` (the playback it was mostly made of, if any) was moving:
    /// its clip sampled where it is and where it was a moment of real time before, so a fitted
    /// or rated playback's velocity is the one that showed. A pose still fading out underneath
    /// it has spent most of its own velocity, which is let go.
    fn leaving(pose: Weighted, replaced: Option<Playback>, set: &ActionSet) -> Self {
        let mut out = Self { pose, spin: [V3::ZERO; BONE_COUNT], drift: V3::ZERO };
        let Some(p) = replaced else { return out };
        let step = VELOCITY_STEP.min(p.age);
        if step <= 0.0 {
            return out;
        }
        let action = &set.actions[p.id];
        let earlier = match p.fit {
            Some(fit) => fit.clip_time(p.age - step, action.clip.duration(), action.spec.rate),
            None => p.time - step * action.spec.rate,
        };
        let (mut before, mut now) = (Sample::default(), Sample::default());
        action.clip.sample(earlier, &mut before);
        action.clip.sample(p.time, &mut now);
        let capped = |v: V3, most: f32| {
            let speed = v.length();
            if speed > most { v * (most / speed) } else { v }
        };
        for (spin, (a, b)) in out.spin.iter_mut().zip(before.rotations.iter().zip(&now.rotations)) {
            *spin = capped((a.conjugate() * *b).to_scaled_axis() / step, COAST_ANGLE / COAST_TIME);
        }
        out.drift = capped((now.root - before.root) / step, COAST_ROOT / COAST_TIME);
        out
    }
}

/// How much of the legs an action that yields them keeps: how fast its figure moves (0..1), and
/// how far it is in the air (0..1, the gait's; [`ActionSpec::aloft_lower`]).
#[derive(Clone, Copy, Debug, Default)]
struct Yielding {
    moving: f32,
    aloft: f32,
}

/// One of a figure's two channels of actions: what plays in it, and what it replaced fading out
/// under it.
#[derive(Clone, Debug, Default)]
struct Slot {
    playing: Option<Playback>,
    outgoing: Outgoing,
    /// Seconds since the last switch, and over how many what was replaced fades out (0: nothing
    /// of it is left).
    fade: f32,
    seconds: f32,
    /// What played out fades out over its blend-out (a one-shot's channel; a held action stays
    /// at its end).
    ending: bool,
}
impl Slot {
    /// How much of each bone what plays in it owns by itself.
    fn owned(&self, set: &ActionSet, yielding: Yielding) -> [f32; BONE_COUNT] {
        let Some(p) = self.playing else { return [0.0; BONE_COUNT] };
        let a = &set.actions[p.id];
        // Eased like the fade it meets in `share_left`: together they are the share of the new pose.
        let inside = if a.spec.blend_in == 0.0 { 1.0 } else { eased(p.age / a.spec.blend_in) };
        let end = if self.ending && !a.clip.looping && p.time > a.clip.duration() {
            1.0 - eased((p.time - a.clip.duration()) / (a.spec.blend_out * a.spec.rate).max(1e-6))
        } else {
            1.0
        };
        let yielded = (1.0 - yielding.moving * (1.0 - a.spec.moving_lower))
            * (1.0 - yielding.aloft * (1.0 - a.spec.aloft_lower));
        let mut out = a.mask;
        for (i, w) in out.iter_mut().enumerate() {
            let lower = i == 0 || i >= humanoid::bone::THIGH_L;
            *w = *w * inside * end * if lower { yielded } else { 1.0 };
        }
        out
    }
    /// How much of what it replaced is left.
    fn share_left(&self) -> f32 {
        1.0 - if self.seconds == 0.0 { 1.0 } else { eased(self.fade / self.seconds) }
    }
    /// How much of each bone it owns, what it replaced with it.
    fn weights(&self, set: &ActionSet, yielding: Yielding) -> [f32; BONE_COUNT] {
        let mut out = self.owned(set, yielding);
        let left = self.share_left();
        for (w, old) in out.iter_mut().zip(&self.outgoing.pose.weights) {
            *w = (old * left + *w).min(1.0);
        }
        out
    }
    /// Its pose now, and how much of each bone it owns, into `out`: what plays in it, over what it
    /// replaced coasting out. Whether there is any of either.
    fn blend(&self, set: &ActionSet, yielding: Yielding, out: &mut Weighted) -> bool {
        let left = self.share_left();
        match self.playing {
            Some(p) => set.actions[p.id].clip.sample(p.time, &mut out.sample),
            None if left == 0.0 => return false,
            None => out.sample.reset(BONE_COUNT),
        }
        out.weights = self.owned(set, yielding);
        if left == 0.0 {
            return true;
        }
        let old = &self.outgoing.pose;
        // How long the old pose has coasted at the velocity it left with, were that not dying
        // away: it nears `COAST_TIME` and stops.
        let coasted = COAST_TIME * (1.0 - (-self.fade.max(0.0) / COAST_TIME).exp());
        for i in 0..BONE_COUNT {
            let old_w = old.weights[i] * left;
            let new_w = out.weights[i];
            let total = old_w + new_w;
            if old_w > 0.0 {
                let spin = self.outgoing.spin[i];
                let from = if spin == V3::ZERO {
                    old.sample.rotations[i]
                } else {
                    old.sample.rotations[i] * Quat::from_scaled_axis(spin * coasted)
                };
                out.sample.rotations[i] = from.nlerp(out.sample.rotations[i], new_w / total);
            }
            if i == 0 && total > 0.0 {
                let share = new_w / total;
                out.sample.root = (old.sample.root + self.outgoing.drift * coasted).lerp(out.sample.root, share);
                out.sample.contact = std::array::from_fn(|f| {
                    old.sample.contact[f] + (out.sample.contact[f] - old.sample.contact[f]) * new_w / total
                });
            }
            if let Some(h) = FINGERS.iter().position(|f| *f == i)
                && total > 0.0
            {
                out.sample.hands[h] = old.sample.hands[h].blend(out.sample.hands[h], new_w / total);
            }
            out.weights[i] = total.min(1.0);
        }
        true
    }
    /// Switched to `next`, what it replaces fading out over `seconds`, coasting as it was moving.
    fn switch(&mut self, next: Option<Playback>, seconds: f32, set: &ActionSet, yielding: Yielding) {
        let mut pose = Weighted::default();
        self.blend(set, yielding, &mut pose);
        self.outgoing = Outgoing::leaving(pose, self.playing, set);
        self.playing = next;
        self.fade = 0.0;
        self.seconds = seconds;
    }
}

/// A figure's actions: a held one in the background, and one-shots over it.
#[derive(Clone, Debug)]
pub struct ActionLayer {
    shot: Slot,
    held: Slot,
    yielding: Yielding,
}
impl Default for ActionLayer {
    fn default() -> Self {
        Self { shot: Slot { ending: true, ..Slot::default() }, held: Slot::default(), yielding: Yielding::default() }
    }
}
impl ActionLayer {
    /// Start a one-shot (or an explicit loop). Equal priority can retrigger; lower priority
    /// cannot interrupt until the one playing is past its follow-through ([`FOLLOW`]) or its clip's
    /// end. The background held action continues underneath.
    pub fn play(&mut self, id: usize, set: &ActionSet) -> bool {
        self.start(id, set, None)
    }
    /// [`ActionLayer::play`], fitted to a span it fills exactly (see [`Fit`]) instead of at its
    /// action's rate.
    pub fn play_fitted(&mut self, id: usize, set: &ActionSet, fit: Fit) -> bool {
        self.start(id, set, Some(fit))
    }
    /// Re-time the one-shot playing, if it is action `id`, from where its clip is now: `fit` read
    /// from this moment (its `from` set to the clip's present time), nothing restarted or blended.
    /// Whether it was playing.
    pub fn refit(&mut self, id: usize, fit: Fit) -> bool {
        let Some(p) = self.shot.playing.as_mut().filter(|p| p.id == id) else { return false };
        p.fit = Some(Fit { from: p.time, ..fit });
        p.age = 0.0;
        true
    }
    fn start(&mut self, id: usize, set: &ActionSet, fit: Option<Fit>) -> bool {
        let Some(next) = set.actions.get(id) else { return false };
        if self.shot.playing.is_some_and(|p| {
            let playing = &set.actions[p.id];
            // From its follow-through on, or, without one, played out: fading, it guards nothing.
            let guarded = playing.clip.events.get(FOLLOW).copied().unwrap_or(playing.clip.duration());
            let recovering = p.released || (!playing.clip.looping && p.time >= guarded);
            playing.spec.priority > next.spec.priority && !recovering
        }) {
            return false;
        }
        self.shot.switch(Some(Playback::new(id, fit)), next.spec.blend_in, set, self.yielding);
        true
    }
    /// Let the one-shot playing, if it is action `id`, guard nothing from here on: it plays on to its
    /// end, but any action may take over from it at once (what played it has let its figure go).
    /// Whether it was playing.
    pub fn release(&mut self, id: usize) -> bool {
        let Some(p) = self.shot.playing.as_mut().filter(|p| p.id == id) else { return false };
        p.released = true;
        true
    }
    /// Cut the one-shot playing short, if it is action `id`: it stops where it is (none of its
    /// later events is reported, nothing of it plays on) and the pose it had reached fades out
    /// over its action's blend-out, coasting on the way it was moving. The held action goes on
    /// underneath, and any action may start over it at once. Whether it was playing.
    pub fn cut(&mut self, id: usize, set: &ActionSet) -> bool {
        if self.active() != Some(id) {
            return false;
        }
        self.shot.switch(None, set.actions[id].spec.blend_out, set, self.yielding);
        true
    }
    /// Change the sustained background action without restarting it every frame. `None`
    /// releases it with its own blend-out; shots and hit reactions still play over it.
    pub fn hold(&mut self, id: Option<usize>, set: &ActionSet) {
        let id = id.filter(|i| *i < set.actions.len());
        if self.held() == id {
            return;
        }
        let seconds = match (id, self.held()) {
            (Some(next), _) => set.actions[next].spec.blend_in,
            (None, Some(last)) => set.actions[last].spec.blend_out,
            (None, None) => 0.0,
        };
        self.held.switch(id.map(|id| Playback::new(id, None)), seconds, set, self.yielding);
    }
    /// Advance wall time, its figure moving at `speed` (m/s over the ground) and `aloft` in the
    /// air (0..1). Events are emitted once per crossed cycle, including time zero on the first
    /// update. The callback borrows names from the shared clips (no event allocation).
    pub fn update(&mut self, dt: f32, speed: f32, aloft: f32, set: &ActionSet, mut event: impl FnMut(&str)) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.25) } else { 0.0 };
        self.yielding = Yielding {
            moving: integra_math::ease::smoothstep(0.15, 0.9, speed),
            aloft: if aloft.is_finite() { aloft.clamp(0.0, 1.0) } else { 0.0 },
        };
        for slot in [&mut self.held, &mut self.shot] {
            slot.fade += dt;
            let Some(p) = &mut slot.playing else { continue };
            let action = &set.actions[p.id];
            p.step(action, dt, &mut event);
            // A one-shot played out leaves nothing, of itself or of what it replaced.
            if slot.ending && !action.clip.looping && p.time >= action.clip.duration() + action.spec.blend_out * action.spec.rate {
                slot.playing = None;
                slot.seconds = 0.0;
            }
        }
    }
    /// Lay its actions over `sample` (the gait's): the held one, then the one-shot. `scratch` is
    /// kept from frame to frame, so it allocates nothing.
    pub fn apply(&self, set: &ActionSet, sample: &mut Sample, scratch: &mut Weighted) {
        for slot in [&self.held, &self.shot] {
            if slot.blend(set, self.yielding, scratch) {
                scratch.lay_over(sample);
            }
        }
    }
    /// How much its actions own each bone (procedural overrides yield to them).
    pub fn weights(&self, set: &ActionSet) -> [f32; BONE_COUNT] {
        let mut out = self.held.weights(set, self.yielding);
        for (w, over) in out.iter_mut().zip(self.shot.weights(set, self.yielding)) {
            *w += (1.0 - *w) * over;
        }
        out
    }
    pub fn active(&self) -> Option<usize> {
        self.shot.playing.map(|p| p.id)
    }
    /// The one-shot playing, and how far into its clip it is (clip seconds: its rate applied,
    /// so it compares with the clip's events).
    pub fn playing(&self) -> Option<(usize, f32)> {
        self.shot.playing.map(|p| (p.id, p.time))
    }
    /// The background action held, if any.
    pub fn held(&self) -> Option<usize> {
        self.held.playing.map(|p| p.id)
    }
}

/// A fade's weight over `0..=1`, level at both ends: what it shapes joins without a step in
/// velocity.
fn eased(x: f32) -> f32 {
    integra_math::ease::smoothstep(0.0, 1.0, x)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-second clip (not looping) with events at its start, part-way and at its end.
    fn set() -> ActionSet {
        let frames = 31;
        let events = [("start", 0.0), ("swing", 0.3), ("contact", 0.5), ("end", 1.0)]
            .into_iter()
            .map(|(n, t)| (n.to_string(), t))
            .collect();
        let mut clip = Clip::new("strike", 30.0, false, 0.0, &super::super::humanoid::BONES, &vec![Quat::IDENTITY; frames * BONE_COUNT]);
        clip.events = events;
        assert_eq!(clip.duration(), 1.0);
        let spec = ActionSpec { rate: 1.5, ..ActionSpec::default() };
        ActionSet { actions: vec![Action { name: "strike".into(), clip, spec, mask: [1.0; BONE_COUNT] }] }
    }

    /// Run `frames` updates of `dt`, returning each frame's events.
    fn run(layer: &mut ActionLayer, set: &ActionSet, dt: f32, frames: usize) -> Vec<Vec<String>> {
        (0..frames)
            .map(|_| {
                let mut out = Vec::new();
                layer.update(dt, 0.0, 0.0, set, |e| out.push(e.to_string()));
                out
            })
            .collect()
    }

    #[test]
    fn fitted_shots_report_each_event_once_on_its_moment() {
        let set = set();
        let fit = Fit { from: 0.0, hold: None, mark: 0.5, at: 0.2, end: 0.6 };
        let mut layer = ActionLayer::default();
        assert!(layer.play_fitted(0, &set, fit));
        assert_eq!(layer.playing(), Some((0, 0.0)));
        let dt = 0.01;
        let frames = run(&mut layer, &set, dt, 120);
        let when = |name: &str| -> Vec<usize> {
            frames.iter().enumerate().filter(|(_, e)| e.iter().any(|e| e == name)).map(|(i, _)| i).collect()
        };
        // Frame i ends at (i + 1) * dt seconds after the start.
        let frame_at = |seconds: f32| (seconds / dt).ceil() as usize - 1;
        assert_eq!(when("start"), [0]);
        assert_eq!(when("swing"), [frame_at(fit.at * 0.3 / fit.mark)]);
        assert_eq!(when("contact"), [frame_at(fit.at)], "the contact frame lands on the fitted moment");
        assert_eq!(when("end"), [frame_at(fit.end)]);
        assert_eq!(frames.iter().map(Vec::len).sum::<usize>(), 4, "{frames:?}");
        assert_eq!(layer.playing(), None, "done, faded out at its own rate");
    }

    /// Given longer than its own pace needs, a fitted clip with a hold winds up at its own pace to
    /// the hold, lingers there creeping on a little, and strikes at its own pace into its mark when
    /// fitted; given no longer, it runs evenly as one without.
    #[test]
    fn a_fit_with_a_hold_lingers_there_and_strikes_at_its_own_pace() {
        let (duration, rate) = (1.0, 1.5);
        let (hold, mark, at) = (0.3, 0.5, 2.0);
        let fit = Fit { from: 0.0, hold: Some(hold), mark, at, end: at + 0.5 };
        let t = |age: f32| fit.clip_time(age, duration, rate);
        let reached = hold / rate;
        assert!((t(reached * 0.5) - hold * 0.5).abs() < 1e-4, "its wind-up at its own pace");
        assert!((t(reached) - hold).abs() < 1e-4, "at its hold as its own pace brings it there");
        let strike = (mark - hold) / rate;
        let lingering = t(at - strike);
        assert!(
            lingering >= hold && lingering <= hold + CREEP_REACH * (mark - hold) + 1e-4,
            "crept no further than its reach: {lingering}"
        );
        assert!(
            t(at * 0.5) < hold + CREEP_REACH * (mark - hold) + 1e-4,
            "still near its hold half way: {}",
            t(at * 0.5)
        );
        let step = 0.01;
        let into = (t(at - step) - t(at - 2.0 * step)) / step;
        assert!(into >= rate - 1e-2, "the strike at its own pace at least: {into}");
        assert!((t(at) - mark).abs() < 1e-4, "its mark when fitted: {}", t(at));
        let mut last = 0.0;
        for k in 0..=200 {
            let now = t(at * k as f32 / 200.0);
            assert!(now + 1e-5 >= last, "never back: {now} after {last}");
            last = now;
        }
        // No more time than its own pace needs: evenly, the hold not met.
        let quick = Fit { at: 0.2, end: 0.6, ..fit };
        let even = Fit { hold: None, ..quick };
        for age in [0.05, 0.1, 0.15, 0.3] {
            assert_eq!(quick.clip_time(age, duration, rate), even.clip_time(age, duration, rate));
        }
        // A short wait creeps at its creep's pace, short of its reach.
        let short = Fit { at: mark / rate + 0.2, ..fit };
        let crept = short.clip_time(reached + 0.1, duration, rate) - hold;
        assert!((crept - CREEP * rate * 0.1).abs() < 1e-3, "{crept}");
    }

    /// Re-timed from past its hold (lingering, or nearer the strike), a fit lingers where it is
    /// and still strikes at its own pace into its mark; re-timed over and over it creeps no further
    /// than its reach.
    #[test]
    fn a_fit_re_timed_past_its_hold_lingers_where_it_is() {
        let (duration, rate, hold, mark) = (1.0, 1.0, 0.3, 0.5);
        let reach = hold + CREEP_REACH * (mark - hold);
        let from = 0.35;
        let fit = Fit { from, hold: Some(hold), mark, at: 1.0, end: 1.5 };
        assert!((fit.clip_time(0.0, duration, rate) - from).abs() < 1e-5, "from where it is");
        assert!((fit.clip_time(0.5, duration, rate) - from).abs() < 1e-3, "lingering there: past its reach, no creep");
        assert!((fit.clip_time(1.0, duration, rate) - mark).abs() < 1e-4);
        // Re-timed every frame of a long wait.
        let (mut time, dt) = (hold, 1.0 / 60.0);
        for k in 0..240 {
            let left = 5.0 - k as f32 * dt;
            time = Fit { from: time, hold: Some(hold), mark, at: left, end: left + 0.5 }.clip_time(dt, duration, rate);
        }
        assert!(time <= reach + 1e-4, "{time}");
    }

    /// A playing shot re-timed goes on from where its clip is, reaching its new mark when told,
    /// each event still reported once; another action's shot is not touched.
    #[test]
    fn a_shot_refitted_goes_on_from_where_it_is() {
        let set = set();
        let mut layer = ActionLayer::default();
        layer.play(0, &set);
        let dt = 0.01;
        run(&mut layer, &set, dt, 25);
        let (_, from) = layer.playing().unwrap();
        assert!(!layer.refit(1, Fit { from: 0.0, hold: None, mark: 0.5, at: 0.4, end: 0.6 }), "not the one playing");
        assert!(layer.refit(0, Fit { from: 0.0, hold: None, mark: 0.5, at: 0.4, end: 0.6 }));
        let frames = run(&mut layer, &set, dt, 50);
        let (_, after) = layer.playing().unwrap();
        assert!(after > from, "on from where it was");
        let contact = frames.iter().position(|e| e.iter().any(|e| e == "contact")).unwrap();
        assert!(contact.abs_diff((0.4 / dt).round() as usize) <= 1, "the contact lands as re-timed: frame {contact}");
        assert_eq!(frames.iter().flatten().filter(|e| *e == "swing").count(), 0, "passed before, not reported again");
    }

    #[test]
    fn events_crossed_in_the_frame_a_shot_starts_are_reported() {
        let set = set();
        // Its contact frame at once: everything up to the mark is crossed in the first frame.
        let mut layer = ActionLayer::default();
        layer.play_fitted(0, &set, Fit { from: 0.0, hold: None, mark: 0.5, at: 0.0, end: 0.3 });
        let first = run(&mut layer, &set, 1.0 / 60.0, 1).remove(0);
        assert_eq!(first, ["contact", "start", "swing"], "in the clip's event order (by name)");
        let (_, time) = layer.playing().unwrap();
        assert!(time > 0.5 && time < 1.0, "past the mark: {time}");
        // A frame long enough to cross the whole fitted span.
        let mut layer = ActionLayer::default();
        layer.play_fitted(0, &set, Fit { from: 0.0, hold: None, mark: 0.5, at: 0.05, end: 0.1 });
        assert_eq!(run(&mut layer, &set, 0.2, 1).remove(0), ["contact", "end", "start", "swing"]);
        // At the action's own rate, the same.
        let mut layer = ActionLayer::default();
        layer.play(0, &set);
        assert_eq!(run(&mut layer, &set, 0.25, 1).remove(0), ["start", "swing"]);
    }

    #[test]
    fn in_the_air_an_action_that_yields_its_legs_leaves_them_to_the_gait() {
        let mut set = set();
        let mut blow = set.actions[0].clone();
        blow.name = "blow".into();
        blow.spec.blend_in = 0.0;
        blow.spec.moving_lower = 1.0;
        blow.spec.aloft_lower = 0.0;
        set.actions.push(blow);
        let (thigh, chest) = (humanoid::bone::THIGH_L, humanoid::bone::CHEST);
        let owned = |id: usize, aloft: f32| {
            let mut layer = ActionLayer::default();
            layer.play(id, &set);
            layer.update(0.1, 0.0, aloft, &set, |_| {});
            (layer.weights(&set)[thigh], layer.weights(&set)[chest], layer.weights(&set)[0])
        };
        assert_eq!(owned(1, 0.0), (1.0, 1.0, 1.0), "on the ground the blow is the whole body's");
        assert_eq!(owned(1, 1.0), (0.0, 1.0, 0.0), "in the air its arms cut, the jump keeps the legs");
        assert_eq!(owned(1, 0.5).0, 0.5, "half way, half each");
        assert_eq!(owned(0, 1.0), (1.0, 1.0, 1.0), "one authored for the air keeps its own legs");
    }

    #[test]
    fn an_action_tuned_out_of_bounds_is_an_error() {
        let clip = set().actions[0].clip.clone();
        let sound = ActionSpec::default;
        let wrong = [
            ActionSpec { rate: 0.0, ..sound() },
            ActionSpec { blend_in: -0.1, ..sound() },
            ActionSpec { blend_out: f32::NAN, ..sound() },
            ActionSpec { weight: 1.1, ..sound() },
            ActionSpec { moving_lower: -0.1, ..sound() },
            ActionSpec { aloft_lower: 1.1, ..sound() },
            ActionSpec { aloft_lower: -0.1, ..sound() },
            ActionSpec { aloft_lower: f32::NAN, ..sound() },
        ];
        for spec in wrong {
            let said = set().add("again".into(), clip.clone(), spec.clone());
            assert_eq!(said, Err("again: invalid action tuning".to_string()), "{spec:?}");
        }
        assert_eq!(set().add("again".into(), clip, sound()), Ok(1));
    }

    #[test]
    fn a_lower_priority_shot_takes_over_once_the_playing_one_follows_through() {
        let mut set = set();
        let mut weak = set.actions[0].clone();
        weak.name = "weak".into();
        weak.spec.priority = 1;
        set.actions.push(weak);
        let (strong, weak) = (0, 1);
        let mut layer = ActionLayer::default();
        assert!(layer.play(strong, &set));
        run(&mut layer, &set, 0.1, 1);
        assert!(!layer.play(weak, &set), "guarded before its follow-through");
        assert_eq!(layer.active(), Some(strong));
        // With a follow-through: once past it, anything takes over.
        set.actions[strong].clip.events.insert(FOLLOW.to_string(), 0.4);
        assert!(!layer.play(weak, &set), "not yet past it");
        run(&mut layer, &set, 0.1, 2);
        assert!(layer.play(weak, &set), "recovering: it yields");
        assert_eq!(layer.active(), Some(weak));
        // Equal or higher priority interrupts at any time.
        assert!(layer.play(strong, &set));
        assert!(layer.play(strong, &set));
    }

    /// Played out, a shot of the highest priority guards nothing while it fades: a blow pressed as
    /// a long gesture ends is seen, not swallowed by the pose the gesture leaves.
    #[test]
    fn a_shot_played_out_yields_to_any_while_it_fades() {
        let (dt, mut set) = (1.0 / 60.0, set());
        let mut weak = set.actions[0].clone();
        weak.name = "weak".into();
        weak.spec.priority = 1;
        set.actions.push(weak);
        let (strong, weak) = (0, 1);
        set.actions[strong].spec.blend_out = 0.5;
        let frames = (set.actions[strong].clip.duration() / (dt * set.actions[strong].spec.rate)).ceil() as usize;
        let mut layer = ActionLayer::default();
        assert!(layer.play(strong, &set));
        run(&mut layer, &set, dt, frames - 2);
        assert!(!layer.play(weak, &set), "guarded to its end");
        run(&mut layer, &set, dt, 3);
        assert_eq!(layer.active(), Some(strong), "fading still");
        assert!(layer.play(weak, &set), "played out, it guards nothing");
        assert_eq!(layer.active(), Some(weak));
        // Fitted to a span, its end is the span's.
        let mut layer = ActionLayer::default();
        assert!(layer.play_fitted(strong, &set, Fit { from: 0.0, hold: None, mark: 0.5, at: 0.1, end: 0.3 }));
        run(&mut layer, &set, dt, 15);
        assert!(!layer.play(weak, &set), "guarded to its span's end");
        run(&mut layer, &set, dt, 6);
        assert!(layer.play(weak, &set), "its span over, it guards nothing");
    }

    #[test]
    fn a_released_shot_plays_on_and_yields_to_any() {
        let (dt, mut set) = (1.0 / 60.0, set());
        let mut weak = set.actions[0].clone();
        weak.name = "weak".into();
        weak.spec.priority = 1;
        set.actions.push(weak);
        let (strong, weak) = (0, 1);
        let mut layer = ActionLayer::default();
        assert!(!layer.release(strong), "nothing playing");
        assert!(layer.play(strong, &set));
        run(&mut layer, &set, dt, 3);
        assert!(!layer.release(weak), "another action is not the one playing");
        assert!(!layer.play(weak, &set), "guarded");
        let reached = layer.playing();
        assert!(layer.release(strong));
        assert_eq!(layer.playing(), reached, "it stands where it was");
        run(&mut layer, &set, dt, 3);
        assert!(layer.playing().unwrap().1 > reached.unwrap().1, "and plays on");
        assert!(layer.play(weak, &set), "guarding nothing");
        // Played anew, it guards again.
        assert!(layer.play(strong, &set) && !layer.play(weak, &set));
    }

    #[test]
    fn a_shot_played_again_reports_its_events_again() {
        let set = set();
        let fit = Fit { from: 0.0, hold: None, mark: 0.5, at: 0.1, end: 0.3 };
        let mut layer = ActionLayer::default();
        layer.play_fitted(0, &set, fit);
        let once: usize = run(&mut layer, &set, 0.02, 8).iter().map(Vec::len).sum();
        assert_eq!(once, 3, "start, swing, contact");
        layer.play_fitted(0, &set, fit);
        let again: Vec<String> = run(&mut layer, &set, 0.02, 40).concat();
        assert_eq!(again, ["start", "swing", "contact", "end"]);
    }

    /// The bone the test clips move.
    const ARM: usize = humanoid::bone::FOREARM_L;

    /// A two-second clip turning [`ARM`] about its X at `spin` radians per second (the root
    /// rising at `climb` leg lengths per second), played at its own pace.
    fn turning(spin: f32, climb: f32) -> Action {
        let frames = 61;
        let mut rotations = vec![Quat::IDENTITY; frames * BONE_COUNT];
        for (frame, pose) in rotations.chunks_mut(BONE_COUNT).enumerate() {
            pose[ARM] = Quat::from_axis_angle(V3::X, spin * frame as f32 / 30.0);
        }
        let mut clip = Clip::new("turning", 30.0, false, 0.0, &super::super::humanoid::BONES, &rotations);
        clip.root = (0..frames).map(|frame| V3::Y * (climb * frame as f32 / 30.0)).collect();
        Action { name: "turning".into(), clip, spec: ActionSpec::default(), mask: [1.0; BONE_COUNT] }
    }

    /// A clip holding [`ARM`] turned `angle` about its X, the root `height` up, blending in over
    /// `blend_in` seconds.
    fn holding(angle: f32, height: f32, blend_in: f32) -> Action {
        let mut action = turning(0.0, 0.0);
        action.name = "holding".into();
        action.spec.blend_in = blend_in;
        for frame in 0..action.clip.frames {
            action.clip.set_rotation(frame, ARM, Quat::from_axis_angle(V3::X, angle));
        }
        action.clip.root.fill(V3::Y * height);
        action
    }

    /// What the layer makes of a rest pose: [`ARM`]'s turn about its X, and the root's height.
    fn shown(layer: &ActionLayer, set: &ActionSet) -> (f32, f32) {
        let mut sample = Sample::default();
        layer.apply(set, &mut sample, &mut Weighted::default());
        (sample.rotations[ARM].to_scaled_axis().x, sample.root.y)
    }

    #[test]
    fn an_interrupted_shot_keeps_moving_the_way_it_was_moving() {
        let (spin, climb, dt) = (4.0, 0.5, 1.0 / 240.0);
        // Interrupted after 60 frames, by a clip that holds exactly the pose it had reached: a
        // frozen pose fading into it would stand still.
        let reached = 60.0 * dt;
        let set = ActionSet { actions: vec![turning(spin, climb), holding(spin * reached, climb * reached, 0.12)] };
        let mut layer = ActionLayer::default();
        layer.play(0, &set);
        run(&mut layer, &set, dt, 60);
        let before = shown(&layer, &set);
        assert!((before.0 - spin * reached).abs() < 1e-3, "the clip's own pose: {before:?}");
        assert!(layer.play(1, &set));
        assert_eq!(shown(&layer, &set), before, "no pop at the switch");
        run(&mut layer, &set, dt, 1);
        let after = shown(&layer, &set);
        let (turned, rose) = ((after.0 - before.0) / dt, (after.1 - before.1) / dt);
        assert!((turned - spin).abs() < 0.3 * spin, "the bone turns on at {turned} rad/s, having turned at {spin}");
        assert!((rose - climb).abs() < 0.3 * climb, "the root rises on at {rose}, having risen at {climb}");
        // At a frame's pace too it is still plainly moving the same way.
        let mut layer = ActionLayer::default();
        layer.play(0, &set);
        run(&mut layer, &set, dt, 60);
        layer.play(1, &set);
        run(&mut layer, &set, 1.0 / 60.0, 1);
        let turned = (shown(&layer, &set).0 - before.0) * 60.0;
        assert!(turned > 0.5 * spin && turned < spin, "over a 60 Hz frame: {turned} rad/s");
    }

    #[test]
    fn a_fitted_shots_velocity_is_the_one_that_showed() {
        // Two clip seconds fitted into half a second: it shows four times as fast.
        let (spin, dt) = (1.0, 1.0 / 240.0);
        let set = ActionSet { actions: vec![turning(spin, 0.0), holding(spin, 0.0, 0.12)] };
        let mut layer = ActionLayer::default();
        layer.play_fitted(0, &set, Fit { from: 0.0, hold: None, mark: 0.0, at: 0.0, end: 0.5 });
        run(&mut layer, &set, dt, 30);
        let before = shown(&layer, &set).0;
        layer.play(1, &set);
        assert!((layer.shot.outgoing.spin[ARM].x - 4.0 * spin).abs() < 0.05, "{:?}", layer.shot.outgoing.spin[ARM]);
        run(&mut layer, &set, dt, 1);
        let turned = (shown(&layer, &set).0 - before) / dt;
        assert!((turned - 4.0 * spin).abs() < 0.3 * 4.0 * spin, "{turned} rad/s");
    }

    #[test]
    fn coasting_is_bounded_and_ends_on_the_new_pose_exactly() {
        // Turning absurdly fast (most of a turn every frame), interrupted by a clip that holds
        // the pose it had reached: all that moves from there on is the coasting.
        let dt = 1.0 / 240.0;
        let reached = 31.0 * dt;
        let pose = Quat::from_axis_angle(V3::X, 80.0 * reached);
        let set =
            ActionSet { actions: vec![turning(80.0, 40.0), holding(pose.to_scaled_axis().x, 40.0 * reached, 0.2)] };
        let mut layer = ActionLayer::default();
        layer.play(0, &set);
        run(&mut layer, &set, dt, 31);
        layer.play(1, &set);
        assert!((layer.shot.outgoing.spin[ARM].length() - COAST_ANGLE / COAST_TIME).abs() < 1e-3, "capped");
        let (mut furthest, mut highest) = (0.0f32, 0.0f32);
        for _ in 0..48 {
            run(&mut layer, &set, dt, 1);
            let mut sample = Sample::default();
            layer.apply(&set, &mut sample, &mut Weighted::default());
            furthest = furthest.max((pose.conjugate() * sample.rotations[ARM]).angle());
            highest = highest.max(sample.root.y - 40.0 * reached);
        }
        assert!(furthest > 0.1 && furthest <= COAST_ANGLE, "the bone coasted {furthest} rad");
        assert!(highest > 0.03 && highest <= COAST_ROOT, "the root coasted {highest} leg lengths");
        // The fade (0.2 s) is over: the new clip's pose, to the bit.
        let mut blended = Weighted::default();
        assert!(layer.shot.blend(&set, layer.yielding, &mut blended));
        let mut own = Sample::default();
        set.actions[1].clip.sample(layer.playing().unwrap().1, &mut own);
        assert_eq!(blended.sample, own);
        assert_eq!(blended.weights, [1.0; BONE_COUNT]);
    }

    #[test]
    fn a_cut_shot_stops_where_it_is_and_fades_out_without_a_pop() {
        let (spin, dt) = (4.0, 1.0 / 240.0);
        let mut cut = turning(spin, 0.5);
        cut.spec.blend_out = 0.16;
        cut.spec.priority = 12;
        cut.clip.events.insert("contact".into(), 1.0);
        let mut low = holding(0.3, 0.0, 0.05);
        low.spec.priority = 10;
        let set = ActionSet { actions: vec![cut, low] };
        let mut layer = ActionLayer::default();
        // Fitted so its contact (a clip second in) falls a second from now, cut a quarter in.
        layer.play_fitted(0, &set, Fit { from: 0.0, hold: None, mark: 1.0, at: 1.0, end: 2.0 });
        run(&mut layer, &set, dt, 60);
        let before = shown(&layer, &set);
        assert!(before.0 > 0.9, "into its wind-up: {before:?}");
        assert!(!layer.cut(1, &set), "another action is not the one playing");
        assert!(layer.cut(0, &set));
        assert_eq!(layer.active(), None, "nothing plays on");
        assert_eq!(shown(&layer, &set), before, "no pop as it is cut");
        assert!(!layer.cut(0, &set), "nothing left to cut");
        // It coasts on a moment the way it was turning as it fades, never reaches its contact, and
        // is gone once its blend-out has run.
        run(&mut layer, &set, dt, 1);
        let after = shown(&layer, &set);
        assert!((after.0 - before.0).abs() < 0.05, "on from where it was: {after:?} after {before:?}");
        let mut furthest = before.0;
        let events: Vec<String> = (0..48)
            .flat_map(|_| {
                let events = run(&mut layer, &set, dt, 1).remove(0);
                furthest = furthest.max(shown(&layer, &set).0);
                events
            })
            .collect();
        assert!(events.is_empty(), "none of its later events is reported: {events:?}");
        assert!(furthest <= before.0 + COAST_ANGLE, "it never plays on to its contact: {furthest}");
        assert_eq!(shown(&layer, &set), (0.0, 0.0), "gone after its blend-out");
        assert_eq!(layer.weights(&set)[ARM], 0.0);
        // Cut, an action of lower priority starts at once, over the pose it left.
        layer.play_fitted(0, &set, Fit { from: 0.0, hold: None, mark: 1.0, at: 1.0, end: 2.0 });
        run(&mut layer, &set, dt, 60);
        assert!(!layer.play(1, &set), "guarded while it plays");
        layer.cut(0, &set);
        let left = shown(&layer, &set);
        assert!(layer.play(1, &set), "free once it is cut");
        assert_eq!(shown(&layer, &set), left, "no pop as the next one starts");
    }

    #[test]
    fn nothing_playing_means_nothing_coasts() {
        let set = ActionSet { actions: vec![turning(4.0, 0.5), holding(0.3, 0.0, 0.12)] };
        // A first shot, over nothing.
        let mut layer = ActionLayer::default();
        layer.play(0, &set);
        assert_eq!(layer.shot.outgoing.spin, [V3::ZERO; BONE_COUNT]);
        assert_eq!(layer.shot.outgoing.drift, V3::ZERO);
        // A shot started and replaced within the same frame has not moved yet.
        layer.play(1, &set);
        assert_eq!(layer.shot.outgoing.spin, [V3::ZERO; BONE_COUNT]);
        // A held loop taken up over nothing, and one let go of after standing still.
        let mut layer = ActionLayer::default();
        layer.hold(Some(1), &set);
        assert_eq!(layer.held.outgoing.spin, [V3::ZERO; BONE_COUNT]);
        run(&mut layer, &set, 1.0 / 60.0, 30);
        layer.hold(None, &set);
        assert_eq!(layer.held.outgoing.spin, [V3::ZERO; BONE_COUNT]);
        assert_eq!(layer.held.outgoing.drift, V3::ZERO);
        // A shot that played out and faded leaves nothing behind either.
        let mut layer = ActionLayer::default();
        layer.play(0, &set);
        run(&mut layer, &set, 0.1, 30);
        assert_eq!(layer.playing(), None);
        layer.play(1, &set);
        assert_eq!(layer.shot.outgoing.spin, [V3::ZERO; BONE_COUNT]);
        run(&mut layer, &set, 1.0 / 60.0, 1);
        let mut sample = Sample::default();
        layer.apply(&set, &mut sample, &mut Weighted::default());
        assert_eq!(sample.root, V3::ZERO, "nothing drifts");
    }
}
