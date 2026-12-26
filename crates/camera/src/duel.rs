//! The camera of a fight: two bodies composed in one picture ([`Duel`]).
//!
//! A camera that only follows a body, or only looks at a foe, films a fight badly: it stares at the
//! floor when the two are close, climbs over the follower's head when it jumps, and keeps a small
//! foe small. This module answers, for a [`Follower`] and the [`Foe`] it fights, where the eye, the
//! look point, the pitch and the view angle should be so that the picture is composed: the follower
//! low and to one side, the foe's face in the upper third, the horizon in the picture.
//!
//! ```
//! use integra_camera::duel::{Duel, Foe, Follower, Picture, Spec, View};
//! use integra_kernel::math::Vec3;
//!
//! let (spec, mut duel) = (Spec::default(), Duel::default());
//! let me = Follower::standing(Vec3::ZERO, 1.8);
//! let beast = Foe::upright(Vec3::new(0.0, 0.0, -4.0), 2.4, 1.0);
//! for _ in 0..240 {
//!     // Turning the view itself, as a target lock does. `View::Held(look)` leaves it to the player.
//!     duel.update(1.0 / 60.0, &spec, &Picture::whole(16.0 / 9.0), &me, Some(&beast), &[], View::Steered);
//! }
//! let shot = duel.camera(Vec3::new(0.0, 0.9, 0.0), duel.look().aim());
//! assert!(shot.eye.z > 1.5 && shot.eye.y > 1.8, "behind it and over its head: {shot:?}");
//! ```
//!
//! ## How it composes
//!
//! - **The eye's height is its own.** It stands [`Spec::eye`] over the *floor the follower stands
//!   on*, not over the follower: a jump lifts the body in the picture and takes the eye only
//!   [`Spec::follow`] of the way with it (all of it, past [`Spec::trail`]), further only as far as
//!   the body would leave the picture, so the view never climbs over a head because that head jumped.
//! - **The pitch puts the foe's face on its line** ([`Spec::face`] of the way up the picture), as far
//!   as the crosshair stays on the foe's body ([`Spec::body`]): near, the two bodies fill the
//!   picture; far, the crosshair rests on the foe. Both the follower and the foe's head are then
//!   held inside the picture, and the pitch inside [`Spec::pitch`], so the horizon stays in it. Only
//!   a foe on lower ground than the follower's own floor is looked down at further
//!   ([`Spec::below`]).
//! - **The boom comes in with the foe**, from [`Spec::back`]'s far to its near, and is drawn back
//!   (and the view opened, both together) by the least that keeps the two, and whatever else must
//!   be seen ([`Keep`]: a second foe, where a leap will land), inside the picture.
//! - **The follower stands aside**, [`Spec::side`] of its height off the middle, and the view turns a
//!   little past the foe so that the one does not cover the other.
//! - **The free part of the picture** ([`Picture`]) is what the interface leaves: heads are kept
//!   inside it, not under a bar.
//!
//! ## How it moves
//!
//! Each of the six is a value with a speed ([`Pace`]): it gains and loses speed at a bounded rate,
//! brakes in time and never passes a goal that stands still, so no turn starts or stops within a
//! frame. A foe that moves is followed at its own speed, not trailed. **Right over or through the
//! follower the turn holds** ([`Spec::close`]): a foe leaping over turns nothing while it passes,
//! and once it is off again the view comes round one way, the shorter, without changing its mind.
//! The eye never stands in the foe: it rises over it, or comes in before one too tall for that.
//!
//! Everything is in the follower's own heights and in shares of the picture, so the defaults frame a
//! child against a dog and a knight against a giant. [`Duel::update`] does not allocate; it costs a
//! few microseconds (`examples/duel_track.rs` measures it over a recorded fight).
//!
//! What it places is an open-air camera. The crate's [`Rig`](crate::Rig) fits it among walls, as it
//! does any.

use integra_kernel::math;
use integra_kernel::math::Vec3;
use integra_math::ease::{approach, smoothstep};
use integra_math::trig::wrap_angle;
use serde::{Deserialize, Serialize};

/// A view's turn: `yaw` about +Y (0 looks along -Z, positive turns left), `pitch` above 0 looks up;
/// radians.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub yaw: f32,
    pub pitch: f32,
}

impl Look {
    /// The unit vector it looks along.
    pub fn aim(&self) -> Vec3 {
        let ((sin_yaw, cos_yaw), (sin_pitch, cos_pitch)) = (math::sin_cos(self.yaw), math::sin_cos(self.pitch));
        Vec3::new(-sin_yaw * cos_pitch, sin_pitch, -cos_yaw * cos_pitch)
    }

    /// The turn that looks along `aim`.
    pub fn along(aim: Vec3) -> Look {
        let d = aim.normalize_or_zero();
        Look { yaw: math::atan2(-d.x, -d.z), pitch: math::asin(d.y.clamp(-1.0, 1.0)) }
    }
}

/// The body the camera follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Follower {
    /// The middle of its soles.
    pub feet: Vec3,
    /// How tall it stands, metres: the measure of everything in a [`Spec`].
    pub height: f32,
    /// Whether it stands on something: what the eye's height is taken from. In the air, the floor
    /// it left stays its floor until it lands or falls below it.
    pub footed: bool,
}

impl Follower {
    /// One standing at `feet`, `height` tall.
    pub fn standing(feet: Vec3, height: f32) -> Follower {
        Follower { feet, height, footed: true }
    }
}

/// The body it fights, in its real extents: a box of a beast lying along [`Foe::along`], or an
/// upright figure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Foe {
    /// The middle of what it stands on (of the lowest of it, in the air).
    pub feet: Vec3,
    pub height: f32,
    /// How far its sides are from the line down its middle, metres.
    pub girth: f32,
    /// That line, from its middle to either end (level; zero for an upright figure): a beast's half
    /// length less its girth, along the way it lies.
    pub along: Vec3,
    /// Where its face is, and how big its head is about it, metres.
    pub head: Vec3,
    pub head_size: f32,
}

impl Foe {
    /// An upright figure at `feet`, `height` tall and `girth` round, its head at its top.
    pub fn upright(feet: Vec3, height: f32, girth: f32) -> Foe {
        let head_size = (height * 0.12).min(girth);
        Foe { feet, height, girth, along: Vec3::ZERO, head: feet + Vec3::UP * (height - head_size), head_size }
    }

    /// How far `p` is from its side over the ground (negative inside), whatever its height.
    pub fn off(&self, p: Vec3) -> f32 {
        let to = (p - self.feet).horizontal();
        let length = self.along.dot(self.along);
        let t = if length > 1e-6 { (to.dot(self.along) / length).clamp(-1.0, 1.0) } else { 0.0 };
        (to - self.along * t).length() - self.girth
    }
}

/// Something else to keep in the picture, a ball: a second foe, the place a leap will land.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keep {
    pub at: Vec3,
    pub radius: f32,
}

/// The most [`Keep`]s composed for (the rest are left out), so a frame's work is bounded.
pub const KEEPS: usize = 8;

/// How much of each edge of the picture the interface covers, in shares of its width and height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Covered {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

/// The picture: its width per height, and what the interface covers of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    pub aspect: f32,
    pub covered: Covered,
}

impl Picture {
    /// A picture `aspect` wide per high, all of it free.
    pub fn whole(aspect: f32) -> Picture {
        Picture { aspect, covered: Covered::default() }
    }
}

/// Whose the view's direction is this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    /// The duel's: it turns the view to the foe ([`Duel::look`]).
    Steered,
    /// The duel's, and turned just this way, wherever that is: what puts the crosshair on the foe
    /// itself, while the player takes aim at it with something that flies.
    Aimed(Look),
    /// The player's: only the eye, the boom and the view angle are composed, for the way they look.
    Held(Look),
}

/// How a value moves towards its goal: about how long it settles in, seconds; the fastest it goes, a
/// second; and the most that speed changes, a second per second.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pace {
    pub settle: f32,
    pub speed: f32,
    pub gain: f32,
}

/// How a duel is composed (see the module docs). Lengths are in the follower's heights, places in
/// the picture in shares of half its height or width from its middle, angles in degrees.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Spec {
    /// The view's angle, upright: at rest, and the most it opens to keep everything in.
    pub view: (f32, f32),
    /// How far behind the follower the eye stands, over the ground: with a foe in reach, with one
    /// far off, and the most it is drawn back to keep everything in.
    pub back: (f32, f32, f32),
    /// How far off a foe's side is for the first of `back` and for the second.
    pub reach: (f32, f32),
    /// The eye's height over the floor the follower stands on, and over it looking all the way up.
    pub eye: (f32, f32),
    /// How much of the follower's rise off its floor the eye takes with it, and the furthest it
    /// stays behind.
    pub follow: f32,
    pub trail: f32,
    /// How far to the follower's side the eye stands (above 0: to its right, the follower left of
    /// the middle), and how much of that the view turns past the foe for (0: the foe stands as far
    /// aside as the follower; 1: in the middle).
    pub side: f32,
    pub past: f32,
    /// How far up the picture the foe's face goes...
    pub face: f32,
    /// ...as far as the crosshair lies between these shares of its body's height...
    pub body: (f32, f32),
    /// ...and the follower's head, standing on its floor, no higher up the picture than this.
    pub low: f32,
    /// The part of the picture heads are kept in: up, down, and to the sides, of what the interface
    /// leaves.
    pub keep: (f32, f32, f32),
    /// How far down and up the view turns by itself; down at a foe on lower ground; and down to keep
    /// one in the picture that the follower itself has leapt high over...
    pub pitch: (f32, f32),
    pub deep: f32,
    pub aloft: f32,
    /// ...that much lower than it: from the first of these on, all of it at the second.
    pub below: (f32, f32),
    /// Within the first of these of the follower a foe turns the view no more; from the second on,
    /// freely.
    pub close: (f32, f32),
    /// How far off a foe's body the eye stays.
    pub clear: f32,
    /// How each moves: the turn, the pitch, both while aimed ([`View::Aimed`]), the boom, the eye's
    /// height, its side, the view's angle.
    pub turn: Pace,
    pub tilt: Pace,
    pub aim: Pace,
    pub boom: Pace,
    pub rise: Pace,
    pub slide: Pace,
    pub zoom: Pace,
    /// How long the duel takes to have the camera, how long it keeps it after the last foe, and how
    /// long it takes to give it back, seconds.
    pub engage: (f32, f32, f32),
}

impl Default for Spec {
    fn default() -> Self {
        Spec {
            view: (60.0, 68.0),
            back: (1.25, 1.75, 3.4),
            reach: (0.9, 3.5),
            eye: (1.4, 0.55),
            follow: 0.5,
            trail: 1.8,
            side: 0.32,
            past: 0.6,
            face: 0.36,
            body: (0.3, 0.78),
            low: 0.15,
            keep: (0.84, 0.92, 0.8),
            pitch: (30.0, 28.0),
            deep: 62.0,
            aloft: 42.0,
            below: (0.8, 2.4),
            close: (0.15, 0.6),
            clear: 0.3,
            turn: Pace { settle: 0.3, speed: 4.5, gain: 28.0 },
            tilt: Pace { settle: 0.28, speed: 2.5, gain: 20.0 },
            aim: Pace { settle: 0.25, speed: 7.0, gain: 60.0 },
            boom: Pace { settle: 0.28, speed: 8.0, gain: 60.0 },
            rise: Pace { settle: 0.35, speed: 9.0, gain: 45.0 },
            slide: Pace { settle: 0.6, speed: 2.0, gain: 8.0 },
            zoom: Pace { settle: 0.6, speed: 0.6, gain: 2.5 },
            engage: (0.5, 0.8, 0.9),
        }
    }
}

/// An open-air camera: its eye, its look point (the eye looks along the line to it) and its view's
/// angle, radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub eye: Vec3,
    pub target: Vec3,
    pub fov_y: f32,
}

impl Shot {
    /// This camera, `k` (0..1) of the way to `other`: looking the same way as both, where they look
    /// the same way.
    pub fn toward(&self, other: &Shot, k: f32) -> Shot {
        Shot {
            eye: self.eye.lerp(other.eye, k),
            target: self.target.lerp(other.target, k),
            fov_y: self.fov_y + (other.fov_y - self.fov_y) * k,
        }
    }
}

/// A value moving towards a goal with a speed of its own (see [`Pace`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Moving {
    value: f32,
    rate: f32,
    /// The goal last frame, and how fast it moves, smoothed.
    goal: f32,
    lead: f32,
}

/// How quickly a goal's own speed is taken up and let go, seconds, and how much of it is followed: up
/// slowly, so a goal that only steps somewhere is not run past.
const LEAD: (f32, f32, f32) = (0.2, 0.03, 0.85);
/// Of the speed a value may still brake from, how much of its [`Pace::gain`] is counted on: short of
/// all of it, so it settles rather than stops.
const BRAKE: f32 = 0.45;
/// The same where it comes down on something that stands ([`Moving::land`]).
const LANDS: f32 = 0.8;
/// This near its goal, and this slow (a second), a value is put on it.
const SETTLED: (f32, f32) = (2e-4, 2e-3);

impl Moving {
    fn at(value: f32) -> Moving {
        Moving { value, rate: 0.0, goal: value, lead: 0.0 }
    }

    /// `dt` seconds towards `goal`, `off` away (the way it goes: for an angle, round one way).
    fn toward(&mut self, goal: f32, off: f32, moved: f32, pace: &Pace, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        // How fast the goal itself moves; one that was put somewhere else at once is not moving.
        let speed = moved / dt;
        let speed = if speed.abs() > 1.5 * pace.speed { 0.0 } else { speed };
        let gains = speed * self.lead >= 0.0 && speed.abs() > self.lead.abs();
        self.lead += (speed - self.lead) * approach(dt, if gains { LEAD.0 } else { LEAD.1 });
        self.goal = goal;
        let rate = 3.0 / pace.settle.max(1e-3);
        let brake = (2.0 * BRAKE * pace.gain * off.abs()).sqrt();
        let close = (off.abs() * rate).min(brake).min(pace.speed).copysign(off);
        let want = (close + self.lead * LEAD.2).clamp(-pace.speed, pace.speed);
        let step = pace.gain * dt;
        self.rate += (want - self.rate).clamp(-step, step);
        self.value += self.rate * dt;
        let left = off - self.rate * dt;
        if left.abs() < SETTLED.0 && self.rate.abs() < SETTLED.1 && self.lead.abs() < SETTLED.1 {
            self.value += left;
            self.rate = 0.0;
        }
    }

    /// Coming down on `least`, where its goal will stop: no faster than it can brake from, whatever
    /// speed the goal comes down at.
    fn land(&mut self, least: f32, pace: &Pace, dt: f32) {
        let was = self.value - self.rate * dt;
        if self.rate >= 0.0 || was < least {
            return;
        }
        let most = (2.0 * LANDS * pace.gain * (was - least)).sqrt().min((was - least) / dt.max(1e-4));
        if -self.rate > most {
            self.rate = -most;
            self.value = was - most * dt;
        }
    }

    fn to(&mut self, goal: f32, pace: &Pace, dt: f32) {
        self.toward(goal, goal - self.value, goal - self.goal, pace, dt);
    }
}

/// What a frame is composed to: see [`Duel::goal`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct Goal {
    yaw: f32,
    pitch: f32,
    /// Behind the follower over the ground, the eye's height in the world (and where it will be, the
    /// follower on its floor), and its side, metres.
    back: f32,
    eye: f32,
    stands: f32,
    side: f32,
    fov: f32,
    /// How much of the turn is taken (0: right over the follower).
    turn: f32,
}

/// Something that must lie in the picture, seen from the follower's own spot along the view: how far
/// ahead and aside it is, from how low to how high it reaches, half its width, and how much it
/// counts where not everything fits.
#[derive(Clone, Copy, Default)]
struct Item {
    ahead: f32,
    aside: f32,
    low: f32,
    high: f32,
    wide: f32,
    counts: f32,
}

/// The follower counts this much, the foe's head this much, and the limits of the pitch, where not
/// everything fits.
const COUNTS: (f32, f32, f32) = (1.0, 2.5, 8.0);
/// Nearer the eye along the view than this, a thing is beside or behind it and no view holds it:
/// it counts from the second on, metres.
const BESIDE: (f32, f32) = (0.4, 1.2);
/// How much of the turn a foe's head is worth, beside its body: off a way, and standing astride the
/// follower.
const HEAD: (f32, f32) = (0.25, 0.9);
/// A foe this much higher or lower than the follower, in its heights, is leaping past it (or it past
/// the foe): not at all at the first, wholly at the second.
const PAST: (f32, f32) = (0.3, 0.8);
/// How far ahead of a follower's leap and fall the picture is composed, seconds.
const AHEAD: f32 = 0.16;
/// How quickly the speed of its rise is taken up, seconds.
const CLIMBS: f32 = 0.08;
/// The lowest of the follower that must be seen: its waist, a share of its height.
const WAIST: f32 = 0.42;
/// Turned further than this from its goal, a view already going round one way goes on that way,
/// radians, and faster than this, a second.
const ROUND: (f32, f32) = (2.2, 0.25);
/// A follower this many of its heights from where it was a frame before was put there: the camera
/// is placed anew.
const PUT: f32 = 2.5;

/// The camera of one fight, eased from frame to frame (see the module docs). One per view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Duel {
    /// Whether anything was composed yet since it was reset.
    primed: bool,
    yaw: Moving,
    pitch: Moving,
    back: Moving,
    eye: Moving,
    side: Moving,
    fov: Moving,
    /// The follower's floor, and where its feet were.
    floor: Moving,
    feet: Vec3,
    height: f32,
    /// How fast the follower rises, smoothed, metres a second.
    climbs: f32,
    /// How far the duel has the camera, linear in time (0..1), and seconds since the last foe.
    engaged: f32,
    since: f32,
}

impl Duel {
    /// Start over: nothing composed, the camera the game's own.
    pub fn reset(&mut self) {
        *self = Duel::default();
    }

    /// The way the duel looks: the player's turn is this and what they look aside of it.
    pub fn look(&self) -> Look {
        Look { yaw: self.yaw.value, pitch: self.pitch.value }
    }

    /// Take up the view where it is: a duel begins from where the player looks.
    pub fn begin(&mut self, look: Look) {
        self.yaw = Moving::at(look.yaw);
        self.pitch = Moving::at(look.pitch);
    }

    /// How far the duel has the camera (0: the game's own, 1: all of it), eased.
    pub fn engaged(&self) -> f32 {
        smoothstep(0.0, 1.0, self.engaged)
    }

    /// The view's angle as composed, radians.
    pub fn fov_y(&self) -> f32 {
        self.fov.value
    }

    /// One frame, `dt` seconds on: `me` against `foe` (none: the duel is over, and gives the camera
    /// back), with `keeps` to be kept in the picture too, the view's direction `view`'s.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        dt: f32,
        spec: &Spec,
        picture: &Picture,
        me: &Follower,
        foe: Option<&Foe>,
        keeps: &[Keep],
        view: View,
    ) {
        let dt = dt.clamp(0.0, 0.1);
        if self.primed && (me.feet - self.feet).length() > PUT * me.height {
            let kept = (self.look(), self.engaged, self.since);
            self.reset();
            self.begin(kept.0);
            (self.engaged, self.since) = (kept.1, kept.2);
        }
        if self.primed && dt > 0.0 {
            self.climbs += ((me.feet.y - self.feet.y) / dt - self.climbs) * approach(dt, CLIMBS);
        }
        (self.feet, self.height) = (me.feet, me.height);
        self.stand(spec, me, dt);
        self.since = if foe.is_some() { 0.0 } else { self.since + dt };
        let (take, hold, give) = spec.engage;
        self.engaged = if self.since <= hold && (foe.is_some() || self.primed) {
            (self.engaged + dt / take.max(1e-3)).min(1.0)
        } else {
            (self.engaged - dt / give.max(1e-3)).max(0.0)
        };
        if let View::Held(look) = view {
            // The way the player looks is what there is to go on from when it is the duel's again.
            self.begin(look);
        }
        let Some(foe) = foe else {
            if self.engaged <= 0.0 {
                self.primed = false;
            } else {
                self.settle(spec, me, dt);
            }
            return;
        };
        let goal = self.goal(spec, picture, me, foe, keeps, view);
        if !self.primed {
            self.primed = true;
            (self.back, self.eye) = (Moving::at(goal.back), Moving::at(goal.eye));
            (self.side, self.fov) = (Moving::at(goal.side), Moving::at(goal.fov));
        }
        match view {
            View::Steered => self.steer(&spec.turn, &spec.tilt, &goal, dt),
            View::Aimed(_) => self.steer(&spec.aim, &spec.aim, &goal, dt),
            View::Held(_) => {}
        }
        self.back.to(goal.back, &spec.boom.scaled(me.height), dt);
        self.eye.to(goal.eye, &spec.rise.scaled(me.height), dt);
        self.eye.land(goal.stands, &spec.rise.scaled(me.height), dt);
        self.side.to(goal.side, &spec.slide.scaled(me.height), dt);
        self.fov.to(goal.fov, &spec.zoom, dt);
        self.keep_out(spec, me, foe);
    }

    /// The follower's floor: what it stands on, eased; in the air, what it left, or lower as it falls
    /// past it.
    fn stand(&mut self, spec: &Spec, me: &Follower, dt: f32) {
        if !self.primed && self.engaged <= 0.0 {
            self.floor = Moving::at(me.feet.y);
            return;
        }
        let goal = if me.footed { me.feet.y } else { self.floor.goal.min(me.feet.y) };
        self.floor.to(goal, &spec.rise.scaled(me.height), dt);
    }

    /// The turn towards `goal`: one way round, slower the nearer the foe is to being right over the
    /// follower, and held where it is.
    fn steer(&mut self, turn: &Pace, tilt: &Pace, goal: &Goal, dt: f32) {
        let mut off = wrap_angle(goal.yaw - self.yaw.value);
        if off.abs() > ROUND.0 && self.yaw.rate.abs() > ROUND.1 && off.signum() != self.yaw.rate.signum() {
            off += std::f32::consts::TAU.copysign(self.yaw.rate);
        }
        let turn = Pace { speed: turn.speed * goal.turn, ..*turn };
        let moved = wrap_angle(goal.yaw - self.yaw.goal) * goal.turn;
        self.yaw.toward(goal.yaw, off * goal.turn, moved, &turn, dt);
        self.yaw.value = wrap_angle(self.yaw.value);
        self.pitch.to(goal.pitch, tilt, dt);
    }

    /// No foe any more: the picture stays as it was composed while the camera is given back, the
    /// eye at its height over the follower's floor.
    fn settle(&mut self, spec: &Spec, me: &Follower, dt: f32) {
        let eye = self.floor.value + self.risen(spec, me.feet.y, me.height) + spec.eye.0 * me.height;
        self.eye.to(eye, &spec.rise.scaled(me.height), dt);
        self.back.to(spec.back.1 * me.height, &spec.boom.scaled(me.height), dt);
        self.fov.to(spec.view.0.to_radians(), &spec.zoom, dt);
    }

    /// How much of the rise off its floor of a follower `height` tall, its feet at `feet`, the eye takes
    /// with it, metres.
    fn risen(&self, spec: &Spec, feet: f32, height: f32) -> f32 {
        let rise = (feet - self.floor.value).max(0.0);
        (rise * spec.follow).max(rise - spec.trail * height)
    }

    /// The composition for this frame (see the module docs), nothing eased.
    fn goal(&self, spec: &Spec, picture: &Picture, me: &Follower, foe: &Foe, keeps: &[Keep], view: View) -> Goal {
        let h = me.height;
        // Turning by where its body is, its head a little: a beast's swings as it strikes. One standing
        // over the follower is where its head is, unless it (or the follower) is only leaping past.
        let past = smoothstep(PAST.0 * h, PAST.1 * h, (foe.feet.y - me.feet.y).abs());
        let off = (foe.feet - me.feet).horizontal().length();
        let astride = (1.0 - smoothstep(spec.close.0 * h, spec.close.1 * h, off)) * (1.0 - past);
        let to = (foe.feet.lerp(foe.head, HEAD.0 + (HEAD.1 - HEAD.0) * astride) - me.feet).horizontal();
        let apart = to.length();
        let side = spec.side * h;
        let (yaw, turn) = match view {
            View::Held(look) => (look.yaw, 0.0),
            View::Aimed(look) => (look.yaw, 1.0),
            View::Steered => {
                // Past the foe, by what stands it `past` of the way back to the middle.
                let aside = math::asin((side * spec.past / apart.max(side.abs()).max(1e-3)).clamp(-0.5, 0.5));
                let turn = smoothstep(spec.close.0 * h, spec.close.1 * h, apart);
                (wrap_angle(Look::along(to).yaw + aside), turn)
            }
        };
        // Composed as it will be seen once turned; right over the follower, as it is seen now.
        let seen = if turn > 0.0 { self.yaw.value + wrap_angle(yaw - self.yaw.value) * turn } else { yaw };
        let seen = if matches!(view, View::Held(_)) { self.yaw.value } else { seen };
        let ahead = Look { yaw: seen, pitch: 0.0 }.aim();
        let right = Vec3::new(-ahead.z, 0.0, ahead.x);
        let place = |p: Vec3| {
            let d = p - me.feet;
            (d.dot(ahead), d.dot(right) - side)
        };
        let mut items = [Item::default(); KEEPS + 2];
        let (fx, fz) = place(foe.head);
        items[0] = Item {
            ahead: fx,
            aside: fz,
            low: foe.head.y - foe.head_size,
            high: foe.head.y + foe.head_size,
            wide: foe.head_size,
            counts: COUNTS.1,
        };
        // Leaping or falling, it is composed where it will be by the time the camera has moved for it.
        let floor = self.floor.value;
        let feet = (me.feet.y + self.climbs * AHEAD).max(floor);
        items[1] = Item {
            ahead: 0.0,
            aside: -side,
            low: me.feet.y.min(feet) + WAIST * h,
            high: me.feet.y.max(feet) + h,
            wide: 0.15 * h,
            counts: COUNTS.0,
        };
        let kept = keeps.len().min(KEEPS);
        for (item, keep) in items[2..].iter_mut().zip(keeps) {
            let (x, z) = place(keep.at);
            let (low, high) = (keep.at.y - keep.radius, keep.at.y + keep.radius);
            *item = Item { ahead: x, aside: z, low, high, wide: keep.radius, counts: COUNTS.0 };
        }
        let gap = foe.off(me.feet).max(0.0);
        let near = 1.0 - smoothstep(spec.reach.0 * h, spec.reach.1 * h, gap);
        let compose = Compose {
            spec,
            picture,
            items: &items[..2 + kept],
            h,
            back: spec.back.1 + (spec.back.0 - spec.back.1) * near,
            base: floor + self.risen(spec, feet, h),
            whole: feet,
            stands: floor + h,
            low: smoothstep(spec.below.0 * h, spec.below.1 * h, floor - foe.feet.y),
            aloft: smoothstep(spec.below.0 * h, spec.below.1 * h, feet - foe.feet.y),
            foe,
            apart: place(foe.feet).0,
            near,
            held: match view {
                View::Held(look) | View::Aimed(look) => Some(look.pitch),
                View::Steered => None,
            },
        };
        // Drawn back and opened by the least that keeps everything in.
        let mut share = 0.0;
        let mut framed = compose.at(0.0);
        if framed.off > 0.0 {
            let (mut short, mut enough) = (0.0, 1.0);
            framed = compose.at(1.0);
            share = 1.0;
            if framed.off <= 0.0 {
                for _ in 0..8 {
                    let mid = 0.5 * (short + enough);
                    let there = compose.at(mid);
                    if there.off <= 0.0 {
                        (enough, framed, share) = (mid, there, mid);
                    } else {
                        short = mid;
                    }
                }
            }
        }
        let (back, fov) = compose.opened(share);
        // Clear of the foe where the eye would stand: over it, or before one too tall for that.
        let spot = |back: f32| me.feet - ahead * back + right * side;
        let (eye, back) = clear_of(spec, h, foe, framed.eye, back, &spot);
        Goal { yaw, pitch: framed.pitch, back, eye, stands: floor + framed.over, side, fov, turn }
    }

    /// Whatever the easing, the eye stands in no foe: lifted at once out of one it would be in.
    fn keep_out(&mut self, spec: &Spec, me: &Follower, foe: &Foe) {
        let ahead = Look { yaw: self.yaw.value, pitch: 0.0 }.aim();
        let right = Vec3::new(-ahead.z, 0.0, ahead.x);
        let clear = 0.5 * spec.clear * me.height;
        let at = |back: f32| me.feet - ahead * back + right * self.side.value;
        let top = foe.feet.y + foe.height + clear;
        if self.eye.value >= top || self.eye.value < foe.feet.y - clear || foe.off(at(self.back.value)) >= clear {
            return;
        }
        if top - self.eye.value <= LIFT * me.height {
            self.eye.value = top;
        } else {
            let mut back = self.back.value;
            while back > 0.5 * me.height && foe.off(at(back)) < clear {
                back -= 0.05 * me.height;
            }
            self.back.value = back;
        }
    }

    /// The open-air camera for a figure whose middle is drawn at `focus`, looking along `aim` (a unit
    /// vector: [`Duel::look`]'s, or whichever way the player looks aside of it): behind it and to its
    /// side, the eye at the height composed, swinging about the look point as the player looks aside,
    /// and never under the follower's floor.
    pub fn camera(&self, focus: Vec3, aim: Vec3) -> Shot {
        let ahead = aim.horizontal().normalize_or_zero();
        let right = Vec3::new(-ahead.z, 0.0, ahead.x);
        let (sin, cos) = math::sin_cos(self.pitch.value);
        let back = self.back.value;
        let target = Vec3::new(focus.x, self.eye.value + back * sin / cos.max(0.2), focus.z) + right * self.side.value;
        let mut boom = back / cos.max(0.2);
        if aim.y > 1e-3 {
            // Looking up, the eye comes down behind the follower as far as its floor, softly.
            let least = self.floor.value + LOWEST * self.height;
            let room = ((target.y - least) / aim.y).max(0.05);
            let (a, b) = (1.0 / (boom * boom), 1.0 / (room * room));
            boom = 1.0 / (a * a + b * b).sqrt().sqrt();
        }
        Shot { eye: target - aim * boom, target, fov_y: self.fov.value }
    }
}

/// The lowest the eye comes over the follower's floor, looking up, a share of its height.
const LOWEST: f32 = 0.25;
/// A foe is seen over, the eye lifted at most this many of the follower's heights to clear it; past a
/// taller one the boom comes in instead.
const LIFT: f32 = 0.9;

/// Where the eye stands clear of `foe`: `(height, back)` for one wanted at `eye` and `back` metres
/// behind the follower, `spot` where that is over the ground. The nearer the foe, the more of the
/// way over it, so the eye has risen by the time it would be in it.
fn clear_of(spec: &Spec, h: f32, foe: &Foe, eye: f32, back: f32, spot: &dyn Fn(f32) -> Vec3) -> (f32, f32) {
    let clear = spec.clear * h;
    let top = foe.feet.y + foe.height + clear;
    let off = foe.off(spot(back));
    if eye >= top || eye < foe.feet.y - clear || off > clear + 0.5 * h {
        return (eye, back);
    }
    if top - eye <= LIFT * h {
        return (eye + (top - eye) * (1.0 - smoothstep(clear, clear + 0.5 * h, off)), back);
    }
    let mut nearer = back;
    while nearer > 0.6 * h && foe.off(spot(nearer)) < clear {
        nearer -= 0.1 * h;
    }
    (eye, nearer)
}

/// A frame's composition as a function of how far the camera is opened (see [`Duel::goal`]).
struct Compose<'a> {
    spec: &'a Spec,
    picture: &'a Picture,
    items: &'a [Item],
    h: f32,
    /// The boom before it is drawn back, in heights; the floor the eye's height is taken from, with
    /// what it takes of a jump, and with the whole of it.
    back: f32,
    base: f32,
    whole: f32,
    /// The follower's head, standing on its floor.
    stands: f32,
    /// How far the foe is on lower ground, and how far below the follower where it is (0..1).
    low: f32,
    aloft: f32,
    foe: &'a Foe,
    /// How far ahead of the follower the foe's middle is.
    apart: f32,
    /// How near the foe is (1: in reach): the view turns up at nobody a step away of itself.
    near: f32,
    /// The pitch, where it is given.
    held: Option<f32>,
}

/// A composition: the pitch, the eye's height in the world, and by how much (radians) not everything is in the
/// picture (0 or less: it is).
#[derive(Clone, Copy)]
struct Framed {
    pitch: f32,
    eye: f32,
    /// The eye's height over what it is taken from.
    over: f32,
    off: f32,
}

impl Compose<'_> {
    /// The boom (metres) and the view's angle (radians) opened by `share`.
    fn opened(&self, share: f32) -> (f32, f32) {
        let s = self.spec;
        let back = (self.back + (s.back.2 - self.back).max(0.0) * share) * self.h;
        (back, (s.view.0 + (s.view.1 - s.view.0) * share).to_radians())
    }

    fn at(&self, share: f32) -> Framed {
        let s = self.spec;
        let (back, fov) = self.opened(share);
        let half = math::tan(fov * 0.5);
        // The part of the picture heads are kept in, as angles off its middle.
        let up = math::atan(half * s.keep.0 * (1.0 - 2.0 * self.picture.covered.top));
        let down = math::atan(half * s.keep.1 * (1.0 - 2.0 * self.picture.covered.bottom));
        let left = half * self.picture.aspect * s.keep.2 * (1.0 - 2.0 * self.picture.covered.left);
        let right = half * self.picture.aspect * s.keep.2 * (1.0 - 2.0 * self.picture.covered.right);
        let usual = s.pitch.0 + (s.deep - s.pitch.0) * self.low;
        let lowest = usual.max(s.pitch.0 + (s.aloft - s.pitch.0) * self.aloft);
        let (usual, lowest, highest) = (-usual.to_radians(), -lowest.to_radians(), s.pitch.1.to_radians());
        let mut framed = Framed { pitch: self.held.unwrap_or(0.0), eye: 0.0, over: 0.0, off: 0.0 };
        // The eye's height and the pitch each ask for the other: three rounds and they agree.
        for _ in 0..3 {
            let high = smoothstep(0.0, highest.max(1e-3), framed.pitch);
            let over = (s.eye.0 + (s.eye.1 - s.eye.0) * high) * self.h;
            // Up with a jump by what keeps the follower's head in the picture as it is pitched for the
            // foe, never by more than the jump: the pitch is the foe's, the eye's height the follower's.
            let (low, whole) = (self.base + over, self.whole.max(self.base) + over);
            let eye = (self.items[1].high - back * math::tan(framed.pitch + up)).clamp(low, whole);
            let mut off: f32 = 0.0;
            let (mut least, mut most) = ((lowest, COUNTS.2), (highest, COUNTS.2));
            for (k, item) in self.items.iter().enumerate() {
                let depth = item.ahead + back;
                let seen = smoothstep(BESIDE.0, BESIDE.1, depth);
                if seen <= 0.0 {
                    continue;
                }
                // Of the follower's head, what the eye cannot make good by rising.
                let from = if k == 1 { whole } else { eye };
                let top = math::atan2(item.high - from, depth) - up;
                let foot = math::atan2(item.low - eye, depth) + down;
                if top > least.0 {
                    least = (top, item.counts * seen);
                }
                if foot < most.0 {
                    most = (foot, item.counts * seen);
                }
                let wide = (item.aside - item.wide).abs().max((item.aside + item.wide).abs());
                let edge = if item.aside > 0.0 { right } else { left };
                off = off.max((wide / depth - edge) * seen);
            }
            let pitch = match self.held {
                Some(pitch) => {
                    off = off.max(least.0 - pitch).max(pitch - most.0);
                    pitch
                }
                None => {
                    off = off.max(least.0 - most.0);
                    // In reach nothing turns it up but a head about to leave the picture: the eye would
                    // sink behind the follower, whose body then covers the very blow it lands.
                    let wanted = self.wanted(eye, back, half).min(highest * (1.0 - self.near)).max(usual);
                    if least.0 <= most.0 {
                        wanted.clamp(least.0, most.0)
                    } else {
                        (least.0 * least.1 + most.0 * most.1) / (least.1 + most.1)
                    }
                }
            };
            framed = Framed { pitch, eye, over, off };
        }
        framed
    }

    /// The pitch that puts the foe's face on its line, the crosshair on its body.
    fn wanted(&self, eye: f32, back: f32, half: f32) -> f32 {
        let s = self.spec;
        let head = &self.items[0];
        let face = 0.5 * (head.low + head.high);
        let wanted = math::atan2(face - eye, (head.ahead + back).max(BESIDE.1)) - math::atan(half * s.face);
        let on = |share: f32| {
            let y = self.foe.feet.y + share * self.foe.height - eye;
            math::atan2(y, (self.apart + back).max(BESIDE.1))
        };
        let wanted = wanted.clamp(on(s.body.0), on(s.body.1).max(on(s.body.0)));
        let low = math::atan2(self.stands - eye, back) - math::atan(half * s.low);
        wanted.max(low - self.low)
    }
}

impl Pace {
    /// This pace, its speeds a follower's `height`s a second.
    fn scaled(&self, height: f32) -> Pace {
        Pace { settle: self.settle, speed: self.speed * height, gain: self.gain * height }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;
    const HEIGHT: f32 = 1.8;
    const ASPECT: f32 = 16.0 / 9.0;

    /// Where `p` is in the picture of `shot`, in shares of half its size (right and up above 0).
    fn seen(shot: &Shot, p: Vec3) -> (f32, f32) {
        let forward = (shot.target - shot.eye).normalize_or_zero();
        let right = forward.cross(Vec3::UP).normalize_or_zero();
        let (d, half) = (p - shot.eye, math::tan(shot.fov_y * 0.5));
        let depth = d.dot(forward);
        assert!(depth > 0.0, "behind the camera: {p:?} from {shot:?}");
        (d.dot(right) / (depth * half * ASPECT), d.dot(right.cross(forward)) / (depth * half))
    }

    fn inside((x, y): (f32, f32)) -> bool {
        x.abs() < 1.0 && y.abs() < 1.0
    }

    /// A duel run frame by frame: what the camera did, and never did.
    struct Film {
        duel: Duel,
        spec: Spec,
        last: Option<(Look, f32, f32)>,
        /// The most either turn's speed changed in a frame, radians a second.
        jolt: (f32, f32),
        steepest: f32,
    }

    impl Film {
        fn new(look: Look) -> Film {
            let mut duel = Duel::default();
            duel.begin(look);
            Film { duel, spec: Spec::default(), last: Some((look, 0.0, 0.0)), jolt: (0.0, 0.0), steepest: 0.0 }
        }

        fn frame(&mut self, me: &Follower, foe: &Foe, keeps: &[Keep], view: View) -> Shot {
            self.duel.update(DT, &self.spec, &Picture::whole(ASPECT), me, Some(foe), keeps, view);
            let look = self.duel.look();
            if let Some((was, turn, tilt)) = self.last {
                let now = (wrap_angle(look.yaw - was.yaw) / DT, (look.pitch - was.pitch) / DT);
                self.jolt = (self.jolt.0.max((now.0 - turn).abs()), self.jolt.1.max((now.1 - tilt).abs()));
                self.last = Some((look, now.0, now.1));
            } else {
                self.last = Some((look, 0.0, 0.0));
            }
            self.steepest = self.steepest.min(look.pitch);
            let shot = self.duel.camera(me.feet + Vec3::UP * (HEIGHT * 0.5), look.aim());
            let within = foe.off(shot.eye) < 0.0 && (foe.feet.y..foe.feet.y + foe.height).contains(&shot.eye.y);
            assert!(!within, "the eye in the foe: {shot:?}, {foe:?}");
            shot
        }

        fn settle(&mut self, me: &Follower, foe: &Foe, keeps: &[Keep], view: View) -> Shot {
            (0..240).map(|_| self.frame(me, foe, keeps, view)).last().expect("frames")
        }

        /// No turn started or stopped within a frame, nor went faster than it may gain speed.
        fn smooth(&self) {
            let (turn, tilt) = (self.spec.turn.gain * DT * 1.02, self.spec.tilt.gain * DT * 1.02);
            assert!(self.jolt.0 <= turn && self.jolt.1 <= tilt, "{:?} of ({turn}, {tilt})", self.jolt);
        }
    }

    fn me() -> Follower {
        Follower::standing(Vec3::ZERO, HEIGHT)
    }

    /// A beast `height` tall, its side `gap` metres before a follower at the origin looking along -z,
    /// lying toward it, its head at its front.
    fn beast(height: f32, gap: f32) -> Foe {
        let girth = 0.35 * height;
        let along = Vec3::new(0.0, 0.0, 0.5 * height);
        let feet = Vec3::new(0.0, 0.0, -(gap + girth + along.z));
        let head = feet + along + Vec3::new(0.0, 0.85 * height, 0.2 * height);
        Foe { feet, height, girth, along, head, head_size: 0.12 * height }
    }

    #[test]
    fn foes_from_half_its_height_to_ten_times_it_are_composed() {
        for (tall, gap) in [(0.5, 0.6), (1.0, 0.8), (1.3, 1.0), (2.0, 1.5), (3.0, 2.0), (6.0, 6.0), (10.0, 14.0)] {
            let foe = beast(tall * HEIGHT, gap);
            let mut film = Film::new(Look::default());
            let shot = film.settle(&me(), &foe, &[], View::Steered);
            let (mine, face) = (seen(&shot, Vec3::UP * HEIGHT), seen(&shot, foe.head));
            let what = format!("{tall} heights: follower {mine:?}, face {face:?}, {shot:?}");
            assert!(inside(mine) && inside(face), "both in the picture: {what}");
            assert!(mine.0 < -0.08 && mine.1 < 0.35, "the follower low and aside: {what}");
            if tall >= 1.0 {
                assert!(
                    face.1 > mine.1 && (0.15..0.9).contains(&face.1),
                    "its face over it, in the upper part: {what}"
                );
            }
            // The horizon.
            let pitch = film.duel.look().pitch.to_degrees();
            assert!(pitch.abs() < 0.5 * shot.fov_y.to_degrees(), "the horizon in the picture: {what}");
            let fov = shot.fov_y.to_degrees();
            assert!((59.9..68.1).contains(&fov), "{what}");
            film.smooth();
        }
    }

    #[test]
    fn a_far_foe_has_the_crosshair_on_its_body() {
        for gap in [4.0, 9.0, 20.0] {
            let foe = beast(2.3, gap);
            let shot = Film::new(Look::default()).settle(&me(), &foe, &[], View::Steered);
            let look = (shot.target - shot.eye).normalize_or_zero();
            let on = shot.eye + look * ((foe.feet.z - shot.eye.z) / look.z);
            assert!((0.2..2.3).contains(&on.y) && on.x.abs() < foe.girth, "{gap}: {on:?}");
        }
    }

    /// A jump lifts the body in the picture, not the eye over it: the pitch hardly moves, and nothing
    /// jolts as it leaves the ground or lands.
    #[test]
    fn a_jump_neither_climbs_over_the_follower_nor_looks_down_on_it() {
        let foe = beast(2.3, 0.8);
        let mut film = Film::new(Look::default());
        film.settle(&me(), &foe, &[], View::Steered);
        let still = film.duel.look().pitch;
        // Up 3.2 m and down again in a second and a half.
        for k in 0..90 {
            let t = k as f32 / 89.0;
            let up = 3.2 * 4.0 * t * (1.0 - t);
            let jumping = Follower { feet: Vec3::UP * up, height: HEIGHT, footed: up < 0.01 };
            let shot = film.frame(&jumping, &foe, &[], View::Steered);
            assert!(shot.eye.y < up + 1.6 * HEIGHT, "never far over its head: {shot:?} at {up}");
            assert!(inside(seen(&shot, foe.head)), "the foe's face stays in the picture at {up}: {shot:?}");
            assert!(inside(seen(&shot, jumping.feet + Vec3::UP * HEIGHT)), "and the follower's at {up}: {shot:?}");
            let pitch = film.duel.look().pitch;
            assert!((pitch - still).abs().to_degrees() < 12.0, "{} from {}", pitch.to_degrees(), still.to_degrees());
        }
        film.settle(&me(), &foe, &[], View::Steered);
        assert!(film.steepest.to_degrees() > -31.0, "{}", film.steepest.to_degrees());
        film.smooth();
    }

    /// Hauled along a line at a foe, twelve metres in a third of a second, and set down at arm's length of
    /// it: the view neither whips down at the end nor tips over on top of the two, and rests on the foe.
    #[test]
    fn hauled_in_to_arms_length_the_view_neither_whips_nor_tips_over() {
        let foe = Foe::upright(Vec3::ZERO, HEIGHT, 0.4);
        let mut film = Film::new(Look::default());
        let mut fastest = 0.0f32;
        let mut shot = None;
        for k in 0..240 {
            let away = 12.0 - 11.1 * ((k as f32 - 60.0) / 20.0).clamp(0.0, 1.0);
            let me = Follower::standing(Vec3::new(0.0, 0.0, away), HEIGHT);
            let was = film.duel.look().pitch;
            let now = film.frame(&me, &foe, &[], View::Steered);
            fastest = fastest.max((film.duel.look().pitch - was).abs() / DT);
            assert!(inside(seen(&now, foe.head)), "the foe in the picture, frame {k}: {now:?}");
            shot = Some(now);
        }
        assert!(fastest <= film.spec.tilt.speed * 1.01, "turned at {fastest} rad/s");
        assert!(film.steepest.to_degrees() > -31.0, "down by {} degrees", film.steepest.to_degrees());
        let shot = shot.expect("frames");
        let look = (shot.target - shot.eye).normalize_or_zero();
        let on = shot.eye + look * ((foe.feet.z - shot.eye.z) / look.z);
        assert!((0.2..HEIGHT).contains(&on.y), "the crosshair on it: {on:?}");
        film.smooth();
    }

    /// Leapt high over a foe: both stay in the picture, looked down at no further than `Spec::aloft`.
    #[test]
    fn leaping_high_over_a_foe_keeps_both_in_the_picture() {
        let foe = beast(2.3, 0.3);
        let mut film = Film::new(Look::default());
        film.settle(&me(), &foe, &[], View::Steered);
        let stands = film.duel.eye.value;
        for k in 0..150 {
            let t = (k as f32 / 109.0).min(1.0);
            let up = 5.0 * 4.0 * t * (1.0 - t);
            let jumping = Follower { feet: Vec3::UP * up, height: HEIGHT, footed: up < 0.01 };
            let shot = film.frame(&jumping, &foe, &[], View::Steered);
            assert!(shot.eye.y < up + 1.8 * HEIGHT, "never far over its head: {shot:?} at {up}");
            assert!(shot.eye.y > stands - 0.1 * HEIGHT, "nor dips as it lands: {shot:?} at {up}");
            assert!(inside(seen(&shot, foe.head)), "the foe's face stays in the picture at {up}: {shot:?}");
            assert!(inside(seen(&shot, jumping.feet + Vec3::UP * HEIGHT)), "and the follower's at {up}: {shot:?}");
        }
        assert!(film.steepest.to_degrees() > -43.0, "{}", film.steepest.to_degrees());
        film.smooth();
    }

    /// A beast standing over the follower, its head off to one side: the view comes round to the head.
    #[test]
    fn a_beast_astride_is_looked_in_the_face() {
        let feet = Vec3::new(0.3, 0.0, -0.6);
        let along = Vec3::new(1.1, 0.0, 0.0);
        let foe = Foe { feet, height: 2.3, girth: 0.8, along, head: feet + Vec3::new(1.9, 1.0, 0.0), head_size: 0.3 };
        let mut film = Film::new(Look::default());
        let shot = film.settle(&me(), &foe, &[], View::Steered);
        assert!(inside(seen(&shot, foe.head)), "{:?} {shot:?}", seen(&shot, foe.head));
        film.smooth();
    }

    /// A foe leaping over from in front to behind: the turn holds while it passes, then comes round
    /// one way at a bounded speed until it is ahead again.
    #[test]
    fn a_foe_leaping_over_flips_nothing() {
        let mut film = Film::new(Look::default());
        let mut foe = beast(2.3, 1.4);
        film.settle(&me(), &foe, &[], View::Steered);
        let from = foe;
        let mut turned = 0.0f32;
        let mut last = film.duel.look().yaw;
        for k in 0..40 {
            let t = k as f32 / 39.0;
            let by = Vec3::new(0.3 * t, 14.0 * t * (1.0 - t), 7.4 * t);
            foe = Foe { feet: from.feet + by, head: from.head + by, ..from };
            film.frame(&me(), &foe, &[], View::Steered);
            let yaw = film.duel.look().yaw;
            turned += wrap_angle(yaw - last);
            last = yaw;
            if foe.feet.horizontal().length() < film.spec.close.0 * HEIGHT {
                let rate = film.duel.yaw.rate.abs();
                assert!(rate < 0.6, "right over: the turn holds, {rate}");
            }
        }
        // It landed: it faces back at the follower.
        let (feet, along) = (foe.feet, -foe.along);
        foe = Foe { along, head: Vec3::new(feet.x, foe.head.y, 2.0 * feet.z - foe.head.z), ..foe };
        let mut signs = [false; 2];
        for _ in 0..150 {
            film.frame(&me(), &foe, &[], View::Steered);
            let yaw = film.duel.look().yaw;
            let step = wrap_angle(yaw - last);
            assert!(step.abs() <= film.spec.turn.speed * DT * 1.01, "no faster than it may: {step}");
            if step.abs() > 1e-3 {
                signs[usize::from(step > 0.0)] = true;
            }
            turned += step;
            last = yaw;
        }
        assert!(signs != [true, true], "round one way");
        assert!((turned.abs() - std::f32::consts::PI).abs() < 0.4, "to face it: {turned}");
        film.smooth();
    }

    #[test]
    fn a_foe_on_a_roof_and_one_below_are_looked_at_as_far_as_it_takes() {
        // Ten metres up, twelve ahead.
        let up = Vec3::UP * 10.0;
        let foe = beast(2.3, 12.0);
        let foe = Foe { feet: foe.feet + up, head: foe.head + up, ..foe };
        let shot = Film::new(Look::default()).settle(&me(), &foe, &[], View::Steered);
        assert!(inside(seen(&shot, foe.head)) && inside(seen(&shot, Vec3::UP * HEIGHT)), "{shot:?}");
        // The follower on a roof eight metres over it: the only one looked down at steeply.
        let foe = beast(2.3, 2.0);
        let high = Follower::standing(Vec3::UP * 8.0, HEIGHT);
        let mut film = Film::new(Look::default());
        film.duel.update(DT, &film.spec, &Picture::whole(ASPECT), &high, Some(&foe), &[], View::Steered);
        for _ in 0..240 {
            film.duel.update(DT, &film.spec, &Picture::whole(ASPECT), &high, Some(&foe), &[], View::Steered);
        }
        let look = film.duel.look();
        assert!(look.pitch.to_degrees() < -35.0, "{}", look.pitch.to_degrees());
        let shot = film.duel.camera(high.feet + Vec3::UP * 0.9, look.aim());
        assert!(inside(seen(&shot, foe.head)), "{shot:?}");
    }

    #[test]
    fn a_small_crowd_and_the_place_a_leap_lands_are_kept_in() {
        let foe = beast(1.8, 1.5);
        let keeps = [
            Keep { at: Vec3::new(-3.4, 0.9, -3.0), radius: 0.7 },
            Keep { at: Vec3::new(3.6, 0.9, -4.0), radius: 0.7 },
            Keep { at: Vec3::new(0.4, 0.0, 0.2), radius: 0.3 },
        ];
        let alone = Film::new(Look::default()).settle(&me(), &foe, &[], View::Steered);
        for view in [View::Steered, View::Held(Look { yaw: 0.0, pitch: -0.2 })] {
            let mut film = Film::new(Look { yaw: 0.0, pitch: -0.2 });
            let shot = film.settle(&me(), &foe, &keeps, view);
            assert!(keeps.iter().all(|k| inside(seen(&shot, k.at))), "{view:?}: {shot:?}");
            assert!((shot.eye - shot.target).length() > (alone.eye - alone.target).length(), "drawn back for them");
        }
    }

    /// The view left to the player: nothing turns, and what is composed looks the way they look.
    #[test]
    fn a_held_view_is_the_players_and_every_aim_goes_through_one_look_point() {
        let foe = beast(2.3, 3.0);
        let mut film = Film::new(Look::default());
        let look = Look { yaw: 0.6, pitch: -0.3 };
        film.settle(&me(), &foe, &[], View::Held(look));
        assert_eq!(film.duel.look(), look);
        for pitch in [-1.0, -0.4, 0.0, 0.5, 1.2] {
            let aim = Look { yaw: 0.6, pitch }.aim();
            let shot = film.duel.camera(Vec3::UP * 0.9, aim);
            assert!((shot.target - shot.eye).normalize_or_zero().dot(aim) > 0.99999, "{pitch}: {shot:?}");
            assert!(shot.eye.y > 0.2, "over the floor looking up {pitch}: {shot:?}");
        }
    }

    /// A foe walking through where the camera stands is risen over (`Film::frame` asserts the eye is
    /// never in it).
    #[test]
    fn a_foe_walking_through_the_camera_is_risen_over() {
        let ahead = Foe::upright(Vec3::new(0.0, 0.0, -5.0), 1.8, 0.4);
        let mut film = Film::new(Look::default());
        film.settle(&me(), &ahead, &[], View::Held(Look::default()));
        for k in 0..240 {
            let foe = beast(2.3, 1.0);
            let by = Vec3::new(-6.0 + 0.05 * k as f32, 0.0, 4.6);
            let (feet, head) = (foe.feet + by, foe.head + by);
            film.frame(&me(), &Foe { feet, head, ..foe }, &[], View::Held(Look::default()));
        }
    }

    #[test]
    fn a_value_brakes_in_time_and_never_passes_a_goal_that_stands() {
        for (goal, pace) in [(3.0, Spec::default().turn), (0.02, Spec::default().tilt), (-40.0, Spec::default().boom)] {
            for dt in [1.0 / 144.0, 1.0 / 60.0, 1.0 / 30.0] {
                let mut v = Moving::at(0.0);
                v.goal = goal;
                let mut most = 0.0f32;
                for _ in 0..(20.0 / dt) as usize {
                    v.to(goal, &pace, dt);
                    most = most.max(v.value / goal);
                }
                assert!(most < 1.02, "past {goal} by {most} at {dt}");
                assert!((v.value - goal).abs() < 1e-3 && v.rate == 0.0, "there, and still: {v:?}");
            }
        }
    }

    #[test]
    fn it_takes_the_camera_gently_and_gives_it_back() {
        let foe = beast(2.3, 2.0);
        let mut film = Film::new(Look::default());
        film.frame(&me(), &foe, &[], View::Steered);
        assert!(film.duel.engaged() < 0.05, "from where the game had it");
        film.settle(&me(), &foe, &[], View::Steered);
        assert_eq!(film.duel.engaged(), 1.0);
        let mut last = 1.0;
        for _ in 0..150 {
            film.duel.update(DT, &film.spec, &Picture::whole(ASPECT), &me(), None, &[], View::Held(Look::default()));
            let now = film.duel.engaged();
            assert!(now <= last && last - now < 0.05, "{last} to {now}");
            last = now;
        }
        assert_eq!(last, 0.0);
    }
}
