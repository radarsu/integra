//! Tumbling through the air: a whole-body spin about the centre of mass, fitted so the body lies
//! the way it should exactly as it comes down.
//!
//! A heavy blow throws a body: it pitches over along the throw (head back over heels for a blow
//! from ahead, onto its face for one from behind) and rolls about its own length for a push from
//! the side. A spin made up of a fixed rate lands it at whatever angle the flight happens to end
//! on; a lie pose then has to snap or wrench it the rest of the way. [`Tumble`] instead keeps two
//! angles, **pitch** (about the body's left, +X: positive tips it forward onto its front) and
//! **roll** (about its forward axis, +Z: positive lifts its left side and lays it on its right),
//! and fits each one's spin, every frame, so that it reaches its target exactly as the body
//! touches down: on its back, its front or a side ([`Lie`]), chosen from the launch's direction
//! against its facing or given by the caller to match the lie pose it will play.
//!
//! **The fit.** From what the caller knows now ([`Air`]: how high its centre of mass is above
//! where it will lie, how fast it rises, gravity) it works out the time to touchdown `T`, then
//! for each angle the turn still to make `Δ` (the target less where it is, measured the way it
//! turns, plus any number of whole extra turns) and the constant angular acceleration that makes
//! exactly `Δ` in `T` from its rate now: `α = 2(Δ − ωT)/T²`. A plan that would have to turn back
//! (its rate passing through zero before `T`) is replaced by one that slows to a stop exactly on
//! the target and holds there. Of the plans with 0, 1, 2… extra turns it keeps the one that
//! needs the least acceleration, near the spin the launch gave it, within the limits
//! ([`TumbleSpec::max_rate`], [`TumbleSpec::max_accel`]), and holds that choice from frame to
//! frame unless another is clearly better. Re-planned every frame from the state it is in, a
//! constant-acceleration plan is the same plan again (nothing changes while nothing happens), so
//! the fit is smooth; when something does happen (a juggle hit lifting it again, a bounce, a lie
//! changed mid-air) it re-plans from its angle and rate as they are, so neither ever jumps: the
//! rate changes by at most the acceleration limit a frame (and a blow's own kick, [`TumbleSpec::jolt`],
//! as it lands, never faster than the plan it lands on turns on average: a kick that would carry
//! it past a target it could then not stop on is not given) and never turns back.
//!
//! **Weight.** A heavier or larger body turns slower: its [`inertia`](Tumble::launch) (1: a
//! shinobi) divides the spin a launch gives it and the acceleration it may use, and the square
//! root of it divides its fastest rate.
//!
//! **Down.** Once it touches down (no height left and not rising) the tumble holds where it came
//! to ([`Tumble::down`]), its spin dying away ([`Tumble::spin`], what a roll on along the ground
//! may carry on with); lifted again, it fits again from there.
//!
//! Per body: [`Tumble::launch`] as a blow throws it (and again for each blow that lifts it in the
//! air), [`Tumble::update`] every frame it flies, and [`Tumble::rotation`] laid over its pose about
//! its centre of mass. Nothing allocates; a tumble is a few floats. The tuning ([`TumbleSpec`]) is
//! data a game keeps in JSON.
//!
//! ```ignore
//! // A blow throws it: the push in its own axes (+X its left, +Y up, +Z ahead), m/s.
//! tumble.launch(push, Lie::of(push).angles(true), 1.0, &spec);
//! // Every frame while it flies:
//! let air = Air { height: com.y - lying_com_height, vertical: velocity.y, gravity: 9.8 };
//! tumble.update(dt, air, &spec);
//! let turn = tumble.rotation(); // model space, about the centre of mass
//! placement = placement.then(&Rigid::new(turn, com - turn.rotate(com)));
//! if tumble.down() { /* blend into the lie pose */ }
//! ```
//!
//! **Model space** is the rig's: +Y up, the figure facing +Z, its left side at +X.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use serde::{Deserialize, Serialize};

use crate::math::{Quat, V3};

/// The most extra whole turns a fit considers.
const MOST_TURNS: u32 = 6;
/// Another plan replaces the one held only when it costs less than this share of it (and
/// [`SWITCH_MARGIN`] less): hysteresis, so a fit does not flicker between two.
const SWITCH_SHARE: f32 = 0.8;
const SWITCH_MARGIN: f32 = 0.05;
/// Longest time to touchdown reckoned, seconds (a body with no gravity drifts on).
const LONGEST_FLIGHT: f32 = 10.0;
/// Turning slower than this (rad/s), a relaunch may set it turning the other way.
const TURNING: f32 = 1.0;
/// Passed its target by less than this (radians) it is on it.
const PAST: f32 = 0.3;

/// How bodies tumble: their limits and how hard a launch spins them. Every field has a default
/// (`#[serde(default)]`), so data names only what it tunes.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct TumbleSpec {
    /// The fastest a body of inertia 1 turns, radians per second.
    pub max_rate: f32,
    /// The hardest it speeds up or slows its turning, radians per second squared.
    pub max_accel: f32,
    /// The spin a launch gives a body of inertia 1, radians per second per metre a second of push
    /// across it: what the fit keeps near.
    pub kick: f32,
    /// The least spin a launch gives (rad/s), however gentle: a body thrown turns.
    pub least: f32,
    /// The most a blow changes its spin at once (rad/s): the kick of the blow itself, towards the
    /// spin it gives and no faster than its plan turns on average; the rest comes as the fit's
    /// acceleration.
    pub jolt: f32,
    /// How fast its spin dies once it is down, per second.
    pub ground: f32,
    /// How much a fit weighs keeping near the launch's spin against using little acceleration
    /// (0: only the acceleration counts).
    pub keep: f32,
}

impl Default for TumbleSpec {
    fn default() -> TumbleSpec {
        TumbleSpec { max_rate: 14.0, max_accel: 70.0, kick: 0.9, least: 2.0, jolt: 5.0, ground: 12.0, keep: 0.5 }
    }
}

/// What the caller knows of the flight this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Air {
    /// How far its centre of mass is above where it will be lying, metres (0 or less: down).
    pub height: f32,
    /// How fast it rises, m/s (negative: falling).
    pub vertical: f32,
    /// Gravity's pull, m/s² (positive).
    pub gravity: f32,
}

impl Air {
    /// Seconds until it touches down: when its centre of mass, rising at `vertical` and pulled down
    /// by `gravity`, comes down `height`. Zero when it is down already.
    pub fn time_to_touchdown(&self) -> f32 {
        let (h, v, g) = (self.height, self.vertical, self.gravity);
        if h <= 0.0 && v <= 0.0 {
            return 0.0;
        }
        let t = if g > 1e-4 {
            (v + (v * v + 2.0 * g * h).max(0.0).sqrt()) / g
        } else if v < -1e-4 {
            h / -v
        } else {
            LONGEST_FLIGHT
        };
        t.clamp(0.0, LONGEST_FLIGHT)
    }
}

/// How a body lies once it is down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Lie {
    /// On its back (belly up).
    Back,
    /// On its front (face down; a beast on its belly or its feet).
    Front,
    /// On its left side, or its right.
    Left,
    Right,
}

impl Lie {
    /// The lie a push (its own axes: +X its left, +Z ahead) lands a body in: pushed back (a blow
    /// from ahead) on its back, pushed on (from behind) on its front, pushed mostly to one side
    /// onto the side it is pushed towards.
    pub fn of(push: V3) -> Lie {
        if push.x.abs() > push.z.abs() * 1.5 {
            if push.x > 0.0 { Lie::Left } else { Lie::Right }
        } else if push.z > 0.0 {
            Lie::Front
        } else {
            Lie::Back
        }
    }

    /// Its pitch and roll (radians), for a body that stands `upright` (a shinobi, along +Y) or
    /// level (a beast, its spine along +Z).
    pub fn angles(self, upright: bool) -> [f32; 2] {
        match (self, upright) {
            (Lie::Back, true) => [-FRAC_PI_2, 0.0],
            (Lie::Front, true) => [FRAC_PI_2, 0.0],
            (Lie::Back, false) => [0.0, PI],
            (Lie::Front, false) => [0.0, 0.0],
            (Lie::Left, _) => [0.0, -FRAC_PI_2],
            (Lie::Right, _) => [0.0, FRAC_PI_2],
        }
    }
}

/// One angle's spin (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spin {
    /// Radians, as far as it has turned (not wrapped).
    angle: f32,
    /// Radians per second.
    rate: f32,
    /// The way the fit turns it: 1 or -1. Never reversed by the fit.
    way: f32,
    /// Where it should be as it touches down, radians (any whole turn of it will do).
    target: f32,
    /// The spin the launch gave it (rad/s along `way`), what the fit keeps near.
    natural: f32,
    /// The extra whole turns of the plan held.
    turns: Option<u32>,
    /// The plan held stops on the target before touchdown (its rate must not pass zero).
    stops: bool,
    /// The turn left to make on the plan held (radians along `way`).
    left: f32,
    /// The blow's kick still to give (rad/s along `way`): given as it is next fitted, no faster than
    /// the plan it lands on turns.
    kick: f32,
}

impl Spin {
    const REST: Spin = Spin {
        angle: 0.0,
        rate: 0.0,
        way: 1.0,
        target: 0.0,
        natural: 0.0,
        turns: None,
        stops: false,
        left: 0.0,
        kick: 0.0,
    };

    /// Aimed at `target`, turning the way `push` (its share of the launch across this angle, the
    /// way it would turn the body) says, its natural spin `natural`; the blow turns it at once
    /// towards that spin by up to `jolt` (rad/s).
    fn launch(&mut self, target: f32, push: f32, natural: f32, jolt: f32) {
        self.target = target;
        let turning = self.rate.abs() > TURNING;
        if turning {
            self.way = self.rate.signum();
        } else if push.abs() > 1e-3 {
            self.way = push.signum();
        } else {
            // No push across it: the short way round.
            let ahead = (target - self.angle).rem_euclid(TAU);
            self.way = if ahead <= PI { 1.0 } else { -1.0 };
        }
        // A push against the way it already turns slows its wish to turn.
        let along = if push * self.way >= 0.0 { natural } else { -natural };
        self.natural = if turning { (self.natural + along).max(0.0) } else { natural };
        // The blow's own kick: towards its natural spin, by no more than `jolt` (given once its
        // plan is fitted).
        let w = (self.rate * self.way).max(0.0);
        self.kick = if push.abs() > 1e-3 { (self.natural - w).clamp(0.0, jolt) } else { 0.0 };
        self.turns = None;
    }

    /// The acceleration (rad/s² along `way`) of the plan to land on the target in `t` seconds,
    /// within `rate` and `accel` (see the module docs), and whether that plan stops early.
    fn fit(&mut self, t: f32, rate: f32, accel: f32, keep: f32) -> (f32, bool) {
        let w = (self.rate * self.way).max(0.0);
        let base = (self.way * (self.target - self.angle)).rem_euclid(TAU);
        // Just past the target (a stop that could not quite make it) is on it: never a whole
        // turn more for a few degrees.
        let base = if TAU - base < PAST { 0.0 } else { base };
        let t = t.max(1e-4);
        let cost = |turns: u32| {
            let delta = base + TAU * turns as f32;
            let (a, peak, stops) = plan(delta, w, t);
            let over = (a.abs() / accel - 1.0).max(0.0) + (peak / rate - 1.0).max(0.0);
            let cost = a.abs() / accel + keep * (delta / t - self.natural).abs() / rate + 8.0 * over;
            (cost, a, stops, delta)
        };
        let mut best = (u32::MAX, f32::INFINITY, 0.0, false, 0.0);
        for turns in 0..=MOST_TURNS {
            let (c, a, stops, delta) = cost(turns);
            if c < best.1 {
                best = (turns, c, a, stops, delta);
            }
        }
        if let Some(held) = self.turns.filter(|&k| k != best.0) {
            let (c, a, stops, delta) = cost(held);
            if best.1 > c * SWITCH_SHARE - SWITCH_MARGIN {
                best = (held, c, a, stops, delta);
            }
        }
        self.turns = Some(best.0);
        self.stops = best.3;
        self.left = best.4;
        (best.2.clamp(-accel, accel), best.3)
    }

    /// `dt` seconds on (`t` to touchdown), turning as the plan fitted says.
    fn step(&mut self, dt: f32, t: f32, rate: f32, accel: f32, keep: f32) {
        if self.kick > 0.0 {
            // The kick, no faster than the plan it lands on turns on average.
            self.fit(t, rate, accel, keep);
            let w = (self.rate * self.way).max(0.0);
            let average = self.left / t.max(1e-4);
            self.rate = self.way * average.clamp(w, w + self.kick);
            self.kick = 0.0;
        }
        let (a, stops) = self.fit(t, rate, accel, keep);
        let dt = dt.min(t.max(0.0));
        if dt <= 0.0 {
            return;
        }
        let w = (self.rate * self.way).max(0.0);
        let mut next = (w + a * dt).clamp(0.0, rate);
        let mut turned = (w + next) * 0.5 * dt;
        if stops && turned >= self.left && w <= accel * dt {
            // On the target, slow enough to stop there within the limit: stopped there.
            turned = self.left.max(0.0);
            next = 0.0;
        }
        self.angle += self.way * turned;
        self.rate = self.way * next;
        self.left -= turned;
    }
}

/// The plan turning `delta` radians in `t` seconds from a rate `w` (both along the way it
/// turns): its constant acceleration and fastest rate, or, where that plan's rate would have to
/// pass zero before `t`, slowing to a stop exactly on `delta` (and holding there).
fn plan(delta: f32, w: f32, t: f32) -> (f32, f32, bool) {
    if delta >= w * t * 0.5 {
        let a = 2.0 * (delta - w * t) / (t * t);
        (a, w.max(w + a * t), false)
    } else if delta > 1e-6 {
        (-w * w / (2.0 * delta), w, true)
    } else {
        (if w > 1e-6 { -f32::INFINITY } else { 0.0 }, w, true)
    }
}

/// A body's tumble: its pitch and roll as it flies (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tumble {
    pitch: Spin,
    roll: Spin,
    /// Its inertia (1: a shinobi).
    inertia: f32,
    /// Seconds to touchdown as last fitted.
    remaining: f32,
    down: bool,
}

impl Default for Tumble {
    fn default() -> Tumble {
        Tumble { pitch: Spin::REST, roll: Spin::REST, inertia: 1.0, remaining: 0.0, down: true }
    }
}

impl Tumble {
    /// A blow throws it: `push` (the impulse it was given, m/s, in the body's own axes: +X its
    /// left, +Y up, +Z ahead), to land lying at `lie` (pitch and roll, radians: [`Lie::angles`]),
    /// a body of `inertia` (1: a shinobi; a heavier or larger body more). A push back (from ahead)
    /// pitches it back, a push on pitches it forward, a push to a side rolls it that way; a body
    /// already turning keeps the way it turns (a push against it lessens the spin it keeps to).
    /// Lifted again mid-air (a juggle hit), call it again: it re-plans from its angles and rates
    /// as they are, without a jump.
    pub fn launch(&mut self, push: V3, lie: [f32; 2], inertia: f32, spec: &TumbleSpec) {
        self.inertia = inertia.max(1e-3);
        // Pushed back (−Z) it pitches back (negative about +X), never slower than `least`; pushed to
        // its left (+X) its top goes left, rolling it negatively about +Z.
        let pitch = (spec.kick * push.z.abs()).max(spec.least) / self.inertia;
        let roll = spec.kick * push.x.abs() / self.inertia;
        self.pitch.launch(lie[0], push.z, pitch, spec.jolt);
        self.roll.launch(lie[1], -push.x, roll, spec.jolt);
        self.down = false;
    }

    /// Aim at another lie mid-air (the lie pose it will land in changed), keeping its spin.
    pub fn retarget(&mut self, lie: [f32; 2]) {
        self.pitch.target = lie[0];
        self.roll.target = lie[1];
        self.pitch.turns = None;
        self.roll.turns = None;
    }

    /// `dt` seconds on, its flight now as `air` says: each angle re-fitted to land on its target
    /// at touchdown and turned along its plan; down, it holds where it came to and its spin dies
    /// away. Returns the seconds left to touchdown (0: down).
    pub fn update(&mut self, dt: f32, air: Air, spec: &TumbleSpec) -> f32 {
        let t = air.time_to_touchdown();
        let rate = spec.max_rate / self.inertia.sqrt();
        let accel = spec.max_accel / self.inertia;
        if t <= 0.0 {
            self.down = true;
            self.remaining = 0.0;
            let fade = (-spec.ground * dt.max(0.0)).exp();
            self.pitch.rate *= fade;
            self.roll.rate *= fade;
            return 0.0;
        }
        self.down = false;
        self.pitch.step(dt, t, rate, accel, spec.keep);
        self.roll.step(dt, t, rate, accel, spec.keep);
        self.remaining = (t - dt).max(0.0);
        self.remaining
    }

    /// Its turn about its centre of mass (model space): rolled about its own length, then pitched
    /// about its left.
    pub fn rotation(&self) -> Quat {
        (Quat::from_rotation_x(self.pitch.angle) * Quat::from_rotation_z(self.roll.angle)).normalize()
    }

    /// Its pitch and roll so far (radians, not wrapped).
    pub fn angles(&self) -> [f32; 2] {
        [self.pitch.angle, self.roll.angle]
    }

    /// How fast each turns (rad/s): pitch, roll.
    pub fn spin(&self) -> [f32; 2] {
        [self.pitch.rate, self.roll.rate]
    }

    /// Seconds to touchdown as last updated (0: down).
    pub fn remaining(&self) -> f32 {
        self.remaining
    }

    /// It has touched down (or was never launched).
    pub fn down(&self) -> bool {
        self.down
    }

    /// Back to standing: no turn, no spin (a body back on its feet).
    pub fn reset(&mut self) {
        *self = Tumble::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;
    const G: f32 = 9.8;

    /// The angle `a` off `target`, wrapped into -π..π.
    fn off(a: f32, target: f32) -> f32 {
        (a - target + PI).rem_euclid(TAU) - PI
    }

    /// A ballistic flight from `height` rising at `vertical`, every frame of it: (time, air).
    fn flight(height: f32, vertical: f32) -> impl Iterator<Item = Air> {
        (0..).map(move |i| {
            let t = i as f32 * DT;
            Air { height: height + vertical * t - 0.5 * G * t * t, vertical: vertical - G * t, gravity: G }
        })
    }

    /// Fly `tumble` along `airs` until it is down: its angles and rates frame by frame.
    fn fly(tumble: &mut Tumble, airs: impl Iterator<Item = Air>, spec: &TumbleSpec) -> Vec<([f32; 2], [f32; 2])> {
        let mut out = vec![(tumble.angles(), tumble.spin())];
        for air in airs.take(1200) {
            let left = tumble.update(DT, air, spec);
            out.push((tumble.angles(), tumble.spin()));
            if left <= 0.0 && tumble.down() {
                break;
            }
            if air.height + air.vertical * DT <= 0.0 && air.vertical < 0.0 {
                // The next frame finds it down.
                tumble.update(DT, Air { height: 0.0, vertical: 0.0, gravity: G }, spec);
                out.push((tumble.angles(), tumble.spin()));
                break;
            }
        }
        out
    }

    const ARCS: [(f32, f32); 6] = [(0.0, 3.0), (0.2, 5.0), (0.0, 8.0), (1.2, 2.5), (0.4, 10.0), (0.6, 0.0)];

    const PUSHES: [V3; 5] = [
        V3::new(0.0, 4.0, -6.0),
        V3::new(0.0, 5.0, 7.0),
        V3::new(6.0, 3.0, -1.0),
        V3::new(-5.0, 4.0, 2.0),
        V3::new(2.0, 9.0, -2.0),
    ];

    #[test]
    fn it_lands_on_its_target_for_every_arc() {
        let spec = TumbleSpec::default();
        for (height, vertical) in ARCS {
            for push in PUSHES {
                for upright in [true, false] {
                    for lie in [Lie::of(push), Lie::Back, Lie::Front, Lie::Left, Lie::Right] {
                        let target = lie.angles(upright);
                        let mut tumble = Tumble::default();
                        tumble.launch(push, target, 1.0, &spec);
                        let frames = fly(&mut tumble, flight(height, vertical), &spec);
                        let (angles, _) = frames.last().unwrap();
                        let t = Air { height, vertical, gravity: G }.time_to_touchdown();
                        // The lie its push makes on any arc long enough to turn a quarter in (0.35 s
                        // at most); any other lie on an arc long enough for a turn against its push.
                        if t < 0.45 || (lie != Lie::of(push) && t < 0.9) {
                            continue;
                        }
                        for (a, want) in angles.iter().zip(target) {
                            assert!(
                                off(*a, want).abs() < 2f32.to_radians(),
                                "arc ({height}, {vertical}) push {push:?} {lie:?} upright {upright}: landed at {} not {}",
                                a.to_degrees(),
                                want.to_degrees()
                            );
                        }
                        assert!(tumble.down());
                    }
                }
            }
        }
    }

    #[test]
    fn it_never_turns_back_nor_past_its_limits() {
        let spec = TumbleSpec::default();
        for (height, vertical) in ARCS {
            for push in PUSHES {
                for inertia in [0.5, 1.0, 3.0] {
                    let mut tumble = Tumble::default();
                    tumble.launch(push, Lie::of(push).angles(true), inertia, &spec);
                    let ways = [tumble.pitch.way, tumble.roll.way];
                    let rate = spec.max_rate / inertia.sqrt();
                    let accel = spec.max_accel / inertia;
                    let frames = fly(&mut tumble, flight(height, vertical), &spec);
                    // The last frame is the one it is down in (its spin dying on the ground).
                    let flying = frames.len() - 1;
                    for (i, w) in frames[..flying].windows(2).enumerate() {
                        for k in 0..2 {
                            let (r0, r1) = (w[0].1[k], w[1].1[k]);
                            assert!(r1 * ways[k] >= -1e-4, "turned back: {r1} against way {}", ways[k]);
                            assert!(r1.abs() <= rate + 1e-3, "past its fastest: {r1}");
                            // The blow's own kick, as it is first fitted, at most.
                            let jump = if i == 0 { spec.jolt } else { 0.0 } + accel * DT + 1e-3;
                            assert!((r1 - r0).abs() <= jump, "rate jumped {r0} → {r1} at frame {i}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_relaunch_mid_air_replans_without_a_jump() {
        let spec = TumbleSpec::default();
        for push in PUSHES {
            let target = Lie::of(push).angles(true);
            let mut tumble = Tumble::default();
            tumble.launch(push, target, 1.0, &spec);
            let mut frames = vec![(tumble.angles(), tumble.spin())];
            // Flies 0.3 s of a 5 m/s arc...
            for a in flight(0.0, 5.0).take(18) {
                tumble.update(DT, a, &spec);
                frames.push((tumble.angles(), tumble.spin()));
            }
            // ...then a juggle hit lifts it again from where it is, and pushes it on.
            let hit = frames.len();
            let now = Air { height: 5.0 * 0.3 - 0.5 * G * 0.09, vertical: 6.0, gravity: G };
            tumble.launch(V3::new(push.x * 0.5, 6.0, push.z * 0.5), target, 1.0, &spec);
            frames.extend(fly(&mut tumble, flight(now.height, now.vertical), &spec));
            // The last frame is the one it is down in (its spin dying on the ground).
            let flying = frames.len() - 1;
            for (i, w) in frames[..flying].windows(2).enumerate() {
                // The hit's own kick at most (given as the launch is first fitted: the update after
                // each launch), the fit's acceleration otherwise.
                let jump = if i == 0 || i == hit { spec.jolt } else { 0.0 } + spec.max_accel * DT + 1e-3;
                for k in 0..2 {
                    let (a0, a1) = (w[0].0[k], w[1].0[k]);
                    let (r0, r1) = (w[0].1[k], w[1].1[k]);
                    assert!((a1 - a0).abs() <= spec.max_rate * DT + 1e-3, "angle jumped {a0} → {a1}");
                    assert!((r1 - r0).abs() <= jump, "rate jumped {r0} → {r1} at frame {i}");
                }
            }
            let (angles, _) = frames.last().unwrap();
            for (a, want) in angles.iter().zip(target) {
                assert!(
                    off(*a, want).abs() < 2f32.to_radians(),
                    "push {push:?}: landed at {} not {}",
                    a.to_degrees(),
                    want.to_degrees()
                );
            }
        }
    }

    #[test]
    fn a_heavier_body_turns_slower() {
        let spec = TumbleSpec::default();
        let peak = |inertia: f32| {
            let mut tumble = Tumble::default();
            let push = V3::new(0.0, 6.0, -8.0);
            tumble.launch(push, Lie::Back.angles(true), inertia, &spec);
            let frames = fly(&mut tumble, flight(0.0, 7.0), &spec);
            frames.iter().map(|(_, r)| r[0].abs()).fold(0.0, f32::max)
        };
        let (light, heavy) = (peak(1.0), peak(4.0));
        assert!(heavy < light * 0.8, "inertia 4 turns at {heavy} rad/s, inertia 1 at {light}");
    }

    #[test]
    fn down_it_holds_and_its_spin_dies() {
        let spec = TumbleSpec::default();
        let mut tumble = Tumble::default();
        tumble.launch(V3::new(0.0, 5.0, -6.0), Lie::Back.angles(true), 1.0, &spec);
        fly(&mut tumble, flight(0.0, 5.0), &spec);
        let landed = tumble.angles();
        for _ in 0..60 {
            tumble.update(DT, Air { height: 0.0, vertical: 0.0, gravity: G }, &spec);
        }
        assert_eq!(tumble.angles(), landed, "it holds where it came down");
        assert!(tumble.spin()[0].abs() < 1e-3, "its spin died: {:?}", tumble.spin());
        assert_eq!(tumble.remaining(), 0.0);
        // The rotation is the lie's: on its back, its front (+Z) facing up.
        let up = tumble.rotation().rotate(V3::Z);
        assert!(up.y > 0.99, "face up: {up:?}");
    }

    #[test]
    fn the_lie_of_a_push() {
        assert_eq!(Lie::of(V3::new(0.0, 3.0, -5.0)), Lie::Back);
        assert_eq!(Lie::of(V3::new(0.0, 3.0, 5.0)), Lie::Front);
        assert_eq!(Lie::of(V3::new(5.0, 3.0, 1.0)), Lie::Left);
        assert_eq!(Lie::of(V3::new(-5.0, 3.0, -1.0)), Lie::Right);
        // Each lie's turn lays the body as it says: upright, the left side (+X) down on its left.
        let q = |lie: Lie| {
            let [p, r] = lie.angles(true);
            Quat::from_rotation_x(p) * Quat::from_rotation_z(r)
        };
        assert!(q(Lie::Left).rotate(V3::X).y < -0.99);
        assert!(q(Lie::Right).rotate(V3::X).y > 0.99);
        assert!(q(Lie::Front).rotate(V3::Z).y < -0.99, "face down");
        // A level beast on its back: its belly (−Y) up.
        let [p, r] = Lie::Back.angles(false);
        assert!((Quat::from_rotation_x(p) * Quat::from_rotation_z(r)).rotate(V3::Y).y < -0.99);
    }
}
