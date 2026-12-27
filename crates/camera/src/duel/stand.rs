//! Where the eye finds room to stand ([`Duel::look_round`]): beside what is in its way rather than
//! squeezed up against the follower before it.
//!
//! The boom of a fight is short, and the follower backs into things: a pillar, a trunk, a wall's
//! end behind it leaves the boom no room and the follower fills or leaves the picture. A step aside
//! there is room, more often than not, with the view as it was: over the same shoulder further out,
//! or over the other. So the eye stands on one of a few [`places`]; each costs what it loses of the
//! boom, what stands before the lens there on the way to the foe, and how far it is from the usual
//! one. It is asked for where the follower is heading, so the eye is over by the time the follower
//! has backed into what is behind it.
//!
//! In the open this asks after one place, every few frames ([`EASY`]). Only where that one is
//! wanting are the others looked at, [`A_FRAME`] of them a frame.

use super::{Duel, Foe, Follower, Look, Spec};
use crate::{Surroundings, boom};
use integra_kernel::math;
use integra_kernel::math::Vec3;
use integra_math::ease::approach;

/// How many places there are: the usual, two further out, and the three over the other shoulder.
const PLACES: usize = 6;
/// How many of the others are looked at a frame.
const A_FRAME: usize = 1;
/// In the open, a follower slower than this (its heights a second) has the usual place looked at only
/// once in so many frames.
const EASY: (f32, u32) = (3.0, 3);
/// The ball the eye takes with it, and the one that must pass from it to the foe, in the follower's
/// heights: about a camera's clearance, and what leaves the foe seen past it.
const BALL: (f32, f32) = (0.12, 0.1);
/// How far ahead of the follower's motion it looks, seconds, and how quickly that is taken up.
const SOON: f32 = 0.3;
const WATCH: f32 = 0.02;
/// What stands within this many heights of the lens on the way to the foe is in the way.
const BEFORE: f32 = 3.0;
/// What a place costs: all of its boom lost; the foe hidden from right before the lens; as far out as
/// it goes; and over the other shoulder.
const COSTS: (f32, f32, f32, f32) = (1.5, 0.5, 0.15, 0.1);
/// Another place is taken when it is better by this much, and the usual one again when it has been
/// good for this long, seconds.
const BETTER: f32 = 0.15;
const GOOD_FOR: f32 = 0.35;

/// The place the eye has taken and what the others were like.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Stand {
    /// Which of [`places`], and what each cost when it was last looked at.
    place: usize,
    costs: [f32; PLACES],
    /// Which of the others is looked at next.
    next: usize,
    /// How long the usual place has been good, seconds, and frames since it was looked at.
    good: f32,
    idle: u32,
    /// How the follower moves, smoothed, metres a second, and where it was.
    moves: Vec3,
    was: Option<Vec3>,
}

/// The places, by how far to the side they are, in heights.
fn places(spec: &Spec) -> [f32; PLACES] {
    let (side, far) = (spec.side, spec.aside.max(spec.side.abs()).copysign(spec.side));
    let mid = 0.5 * (side + far);
    [side, mid, far, -side, -mid, -far]
}

impl Stand {
    /// How far to the side the eye stands, in heights.
    pub(super) fn side(&self, spec: &Spec) -> f32 {
        places(spec)[self.place]
    }
}

impl Duel {
    /// Look round among what is about the follower for a place where the eye has room, `dt` seconds
    /// on: before each [`Duel::update`], in a game that has walls. Without it the camera is composed as
    /// in the open, and what is in its way is left to the [`Rig`](crate::Rig).
    pub fn look_round(&mut self, dt: f32, spec: &Spec, me: &Follower, foe: Option<&Foe>, space: &dyn Surroundings) {
        let was = self.stand.was.replace(me.feet);
        let Some(foe) = foe.filter(|_| self.primed && spec.aside > spec.side.abs()) else {
            self.stand = Stand { was: Some(me.feet), ..Stand::default() };
            return;
        };
        let mut stand = self.stand;
        if let Some(was) = was.filter(|_| dt > 1e-4) {
            let moved = me.feet - was;
            let jumped = moved.length() > super::PUT * me.height;
            let to = approach(dt, WATCH);
            stand.moves = if jumped { Vec3::ZERO } else { stand.moves.lerp(moved * (1.0 / dt), to) };
        }
        let fast = stand.moves.length() > EASY.0 * me.height;
        stand.good += dt;
        stand.idle += 1;
        if stand.place == 0 && stand.costs[0] < BETTER && !fast && stand.idle < EASY.1 {
            self.stand = stand;
            return;
        }
        stand.idle = 0;
        let (now, soon) = (Looking::new(self, Vec3::ZERO, me, foe, space), stand.moves * SOON);
        let soon = Looking::new(self, soon, me, foe, space);
        let going = (soon.middle - now.middle).length() > 0.1 * me.height;
        let at = places(spec);
        // The worse of a place now and soon. One that will be worse than `than` is not asked for as it is now.
        let cost = |k: usize, than: f32| {
            let dear = dear(spec, at[k]);
            let later = if going { soon.stands(at[k]) + dear } else { 0.0 };
            if later > than {
                return later;
            }
            later.max(now.stands(at[k]) + dear)
        };
        let was_good = stand.place == 0 && stand.costs[0] < BETTER;
        if was_good && going {
            // Good where the follower will be, and it was good on the way there: all that is asked in the open.
            let cost = soon.stands(at[0]);
            if cost < BETTER {
                stand.costs[0] = cost;
                self.stand = stand;
                return;
            }
        }
        stand.costs[0] = cost(0, f32::INFINITY);
        if stand.costs[0] >= BETTER {
            stand.good = 0.0;
        }
        if stand.place != 0 || stand.costs[0] >= BETTER {
            if stand.place != 0 {
                stand.costs[stand.place] = cost(stand.place, f32::INFINITY);
            }
            // The first frame it is wanting, all of them; then a few a frame.
            for _ in 0..if was_good { PLACES - 1 } else { A_FRAME } {
                stand.next = stand.next % (PLACES - 1) + 1;
                if stand.next != stand.place {
                    stand.costs[stand.next] = cost(stand.next, stand.costs[stand.place]);
                }
            }
            let best = (0..PLACES).min_by(|&a, &b| stand.costs[a].total_cmp(&stand.costs[b])).unwrap_or(0);
            if stand.place != 0 && stand.good > GOOD_FOR {
                stand.place = 0;
            } else if best != 0 && stand.costs[best] + BETTER < stand.costs[stand.place] {
                // As it is now, not as it was when it was last looked at.
                stand.costs[best] = cost(best, f32::INFINITY);
                if stand.costs[best] + BETTER < stand.costs[stand.place] {
                    stand.place = best;
                }
            }
        }
        self.stand = stand;
    }
}

/// What a place costs for being further out than the usual, or over the other shoulder.
fn dear(spec: &Spec, side: f32) -> f32 {
    let out = (side.abs() - spec.side.abs()) / (spec.aside - spec.side.abs()).max(1e-3);
    COSTS.2 * out + if side * spec.side < 0.0 { COSTS.3 } else { 0.0 }
}

/// One frame's look round: the follower where it will be, and the camera as it is composed for it.
struct Looking<'a> {
    space: &'a dyn Surroundings,
    h: f32,
    /// The follower's middle, its head as the eye must see it, the look point's height, and the way the
    /// view looks.
    middle: Vec3,
    sight: Vec3,
    high: f32,
    look: Look,
    boom: f32,
    foe: Vec3,
}

impl<'a> Looking<'a> {
    /// With the follower `going` from where it is.
    fn new(duel: &Duel, going: Vec3, me: &Follower, foe: &Foe, space: &'a dyn Surroundings) -> Looking<'a> {
        let h = me.height;
        let from = me.feet + Vec3::UP * (0.5 * h);
        let cos = math::cos(duel.pitch.value).max(0.2);
        let high = duel.eye.value + duel.back.value * math::sin(duel.pitch.value) / cos;
        let far = going.length();
        let middle = if far > 0.1 * h {
            let way = going * (1.0 / far);
            from + way * space.sweep(from, way, far, BALL.0 * h, true)
        } else {
            from
        };
        let look = Look { yaw: duel.yaw.value, pitch: duel.pitch.value };
        let sight = middle + Vec3::UP * space.figure().sight;
        Looking {
            space,
            h,
            middle,
            sight,
            high: high + middle.y - from.y,
            look,
            boom: duel.back.goal / cos,
            foe: foe.head,
        }
    }

    /// What standing `side` heights aside costs.
    fn stands(&self, side: f32) -> f32 {
        let (aim, r) = (self.look.aim(), BALL.0 * self.h);
        let ahead = aim.horizontal().normalize_or_zero();
        let right = Vec3::new(-ahead.z, 0.0, ahead.x) * side.signum();
        let column = Vec3::new(self.middle.x, self.high, self.middle.z);
        let out = side.abs() * self.h;
        let reach = self.space.sweep(column, right, out, r, false);
        let pivot = column + right * reach;
        let free = boom(self.space, pivot, -aim, self.boom, r, self.sight);
        let eye = pivot - aim * free;
        let to = self.foe - eye;
        let far = to.length();
        let before = far.min(BEFORE * self.h);
        let seen = if before > 0.1 {
            self.space.sweep(eye, to * (1.0 / far), before, BALL.1 * self.h, true) / before
        } else {
            1.0
        };
        // Held short of its place it is before the follower's back, whom it does not see past.
        let short = 1.0 - (free / self.boom.max(1e-3)) * (reach / out.max(1e-3)).min(1.0);
        COSTS.0 * short + COSTS.1 * (1.0 - seen)
    }
}
