//! Getting a wedged body out ([`Footholds`]): where it stood lately, whether it is stuck where it
//! is, and where to put it back.
//!
//! **Footholds.** Wherever a body stands upright on its feet, a foothold is left every
//! [`Unwedge::spacing`] it walks, the newest [`FOOTHOLDS`] kept: the way it came.
//!
//! **Stuck.** A tick it steers and goes almost nowhere is a blocked one, and which way it steered
//! is noted (forward, back and either side: [`way`]). Its spot ([`Footholds::here`]) is where it
//! was when it last got anywhere: leaving it by more than [`Unwedge::room`] starts it over, and a
//! blocked tick never does. Once it has spent [`Unwedge::stuck`] blocked ticks there, having tried
//! every way, it is stuck ([`Footholds::track`]).
//!
//! **Out** ([`Footholds::way_out`]): to the newest foothold outside its spot, within
//! [`Unwedge::reach`], that a body still fits on; with none, to the nearest spot within reach that
//! a body fits on and that is in plain sight of it, looked for in rings round its spot. With
//! neither, it stays.
//!
//! What a body fits on, what it sees and what floors there are is the caller's to say: the
//! algorithm reads no world.

use bytemuck::{Pod, Zeroable};
use integra_kernel::math::Vec3;
use serde::{Deserialize, Serialize};

/// How many footholds are kept.
pub const FOOTHOLDS: usize = 4;
/// Every way steered: [`Footholds::tried`] once a body has tried them all.
const EVERY_WAY: u32 = 0b1111;
/// The directions round a spot it is looked for in (unnormalised: the rules' math has no sines),
/// every way at even steps.
const RING_DIRECTIONS: [(f32, f32); 16] = [
    (1.0, 0.0),
    (2.0, 1.0),
    (1.0, 1.0),
    (1.0, 2.0),
    (0.0, 1.0),
    (-1.0, 2.0),
    (-1.0, 1.0),
    (-2.0, 1.0),
    (-1.0, 0.0),
    (-2.0, -1.0),
    (-1.0, -1.0),
    (-1.0, -2.0),
    (0.0, -1.0),
    (1.0, -2.0),
    (1.0, -1.0),
    (2.0, -1.0),
];

/// How a body is judged stuck and put back (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unwedge {
    /// A foothold is left every this far walked (across), metres.
    pub spacing: f32,
    /// How far (across) a body must get from its spot to have got anywhere, metres.
    pub room: f32,
    /// Blocked ticks in one spot, every way, before it is stuck.
    pub stuck: u32,
    /// The furthest it is put from its spot, metres.
    pub reach: f32,
    /// How far apart the rings of spots in sight are looked in, metres.
    pub ring: f32,
    /// A move further than this in a tick was no walk (a respawn, a blink): a new spot, metres.
    pub teleport: f32,
    /// Its box's half height, and how far over a floor it is put down (it settles as it moves).
    pub half_height: f32,
    pub over: f32,
    /// A tick it steers and moves less than this is a blocked one, metres.
    pub blocked: f32,
}

/// A body's way in and its spot: where it stood, and how long it has steered there getting
/// nowhere. Plain data, for a game to keep as its state.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Footholds {
    /// Where it stood upright (the body's centre), newest first; [`Footholds::count`] of them.
    pub footholds: [Vec3; FOOTHOLDS],
    pub count: u32,
    /// Where it was when it last got anywhere (the body's centre).
    pub here: Vec3,
    /// Blocked ticks since.
    pub blocked: u32,
    /// The ways it has steered on those ticks, a bit each ([`way`]).
    pub tried: u32,
}

/// Which way `wish` steers, as a bit of [`Footholds::tried`]: its stronger axis, and which side.
pub fn way(wish: Vec3) -> u32 {
    let bit = if wish.x.abs() >= wish.z.abs() {
        if wish.x > 0.0 { 0 } else { 1 }
    } else if wish.z > 0.0 {
        2
    } else {
        3
    };
    1 << bit
}

impl Footholds {
    /// A body at `pos` with nothing known of it yet.
    pub fn at(pos: Vec3) -> Footholds {
        Footholds { here: pos, ..Footholds::default() }
    }

    /// The kept footholds, newest first.
    pub fn footholds(&self) -> &[Vec3] {
        &self.footholds[..self.count as usize]
    }

    fn leave(&mut self, foothold: Vec3) {
        self.footholds.copy_within(..FOOTHOLDS - 1, 1);
        self.footholds[0] = foothold;
        self.count = (self.count + 1).min(FOOTHOLDS as u32);
    }

    /// Its spot starts over at `pos`.
    pub fn start_over(&mut self, pos: Vec3) {
        self.here = pos;
        self.blocked = 0;
        self.tried = 0;
    }

    /// One tick of a body now at `pos` that was at `last` a tick ago (`None`: it was nowhere):
    /// standing upright on its feet (`upright`), it leaves a foothold; steering `wish` and getting
    /// less than [`Unwedge::blocked`] from `last` while nothing but the place holds it (`free`),
    /// the tick is a blocked one. Whether it is stuck now: the caller looks for its way out
    /// ([`Footholds::way_out`]), then starts its spot over ([`Footholds::start_over`]) whether it
    /// found one or not.
    pub fn track(
        &mut self,
        rules: &Unwedge,
        pos: Vec3,
        last: Option<Vec3>,
        upright: bool,
        wish: Vec3,
        free: bool,
    ) -> bool {
        let put = last.is_none_or(|l| (pos - l).length() > rules.teleport);
        if put || (pos - self.here).horizontal().length() > rules.room {
            self.start_over(pos);
        }
        if upright && self.footholds().first().is_none_or(|f| (pos - *f).horizontal().length() >= rules.spacing) {
            self.leave(pos);
        }
        if wish != Vec3::ZERO && free && last.is_some_and(|l| (pos - l).length() < rules.blocked) {
            self.blocked += 1;
            self.tried |= way(wish);
            if self.blocked >= rules.stuck && self.tried == EVERY_WAY {
                return true;
            }
        }
        false
    }

    /// Where a body stuck in its spot (its centre at `pos`, its feet at `feet`) is put: the newest
    /// foothold outside its spot within reach that `fits`; else the nearest point within reach
    /// that `fits` and that it `sees`, over one of the `floors` at a column (within reach of its
    /// feet's height), looked for ring by ring round its spot. `None` if there is neither.
    pub fn way_out(
        &self,
        rules: &Unwedge,
        pos: Vec3,
        feet: f32,
        fits: impl Fn(Vec3) -> bool,
        sees: impl Fn(Vec3) -> bool,
        floors: impl Fn(f32, f32) -> Vec<f32>,
    ) -> Option<Vec3> {
        let away = |p: Vec3| (p - self.here).horizontal().length();
        if let Some(&foothold) =
            self.footholds().iter().find(|&&f| away(f) > rules.room && away(f) <= rules.reach && fits(f))
        {
            return Some(foothold);
        }
        let rings = ((rules.reach - rules.room) / rules.ring).floor() as u32;
        for ring in 1..=rings {
            let radius = rules.room + ring as f32 * rules.ring;
            let mut nearest: Option<(f32, Vec3)> = None;
            for (dx, dz) in RING_DIRECTIONS {
                let d = Vec3::new(dx, 0.0, dz).normalize_or_zero() * radius;
                let (x, z) = (self.here.x + d.x, self.here.z + d.z);
                for floor in floors(x, z).into_iter().filter(|f| (f - feet).abs() <= rules.reach) {
                    let at = Vec3::new(x, floor + rules.half_height + rules.over, z);
                    let distance = (at - pos).length();
                    if nearest.is_none_or(|(d, _)| distance < d) && fits(at) && sees(at) {
                        nearest = Some((distance, at));
                    }
                }
            }
            if let Some((_, at)) = nearest {
                return Some(at);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: Unwedge = Unwedge {
        spacing: 2.5,
        room: 1.5,
        stuck: 10,
        reach: 10.0,
        ring: 0.5,
        teleport: 8.0,
        half_height: 0.9,
        over: 0.01,
        blocked: 0.05,
    };

    #[test]
    fn a_body_steering_every_way_and_going_nowhere_is_put_back_on_its_way_in() {
        let mut f = Footholds::at(Vec3::new(0.0, 0.9, 0.0));
        // Walk in along x, leaving footholds.
        let mut last = None;
        for i in 0..40 {
            let pos = Vec3::new(i as f32 * 0.25, 0.9, 0.0);
            assert!(!f.track(&RULES, pos, last, true, Vec3::new(1.0, 0.0, 0.0), true));
            last = Some(pos);
        }
        assert_eq!(f.count as usize, FOOTHOLDS);
        // Wedged: every way steered, nowhere got.
        let wedged = last.expect("walked");
        let ways =
            [Vec3::new(1.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, -1.0)];
        let stuck = (0..20).any(|i| f.track(&RULES, wedged, Some(wedged), false, ways[i % 4], true));
        assert!(stuck);
        let out = f.way_out(&RULES, wedged, 0.0, |_| true, |_| true, |_, _| vec![0.0]);
        f.start_over(wedged);
        let out = out.expect("a foothold");
        assert!((out - wedged).horizontal().length() > RULES.room && out.x < wedged.x, "{out:?}");
        // Held by something else, it never counts.
        let mut held = Footholds::at(wedged);
        assert!(!(0..40).any(|i| held.track(&RULES, wedged, Some(wedged), false, ways[i % 4], false)));
    }

    #[test]
    fn with_no_foothold_it_goes_to_the_nearest_spot_in_sight() {
        let f = Footholds::at(Vec3::new(0.0, 0.9, 0.0));
        let out = f.way_out(&RULES, Vec3::new(0.0, 0.9, 0.0), 0.0, |p| p.x > 0.0, |_| true, |_, _| vec![0.0]);
        let out = out.expect("in sight");
        assert!(out.x > 0.0 && ((out - Vec3::new(0.0, 0.9, 0.0)).horizontal().length() - 2.0).abs() < 1e-4);
        assert_eq!(f.way_out(&RULES, Vec3::ZERO, 0.0, |_| false, |_| true, |_, _| vec![0.0]), None);
    }
}
