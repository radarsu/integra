//! Keeping agents out of each other's way ([`avoid`]): the velocity nearest the one wanted that
//! runs into no neighbour soon.
//!
//! **Optimal reciprocal collision avoidance** (ORCA: van den Berg, Guy, Lin and Manocha,
//! *Reciprocal n-body collision avoidance*, 2011). The velocities relative to a neighbour that
//! would touch it within the horizon are a cone with a round tip; the least change that leaves it
//! is halved, as the neighbour does the other half, which leaves each agent a half-plane of
//! velocities ([`Side`]). Where the velocity wanted lies in every one of them it is taken as it
//! is; else the nearest to it that does, no faster than it, found exactly by a linear program of
//! two variables, a half-plane at a time ([`nearest`]). In a crowd too tight for any, the one that
//! breaks the half-planes least ([`least`]). Two that touch already part within [`PART`].
//!
//! **Keeping right.** Agents that meet head on, all alike, are each left where they are by the
//! nearest velocity. So of two ways round a neighbour just as near the right one is taken, and
//! with a neighbour ahead what is wanted is first turned a little to the right ([`ASIDE`]):
//! everybody goes round the same way.
//!
//! Neighbours are taken in the order given (the caller's: by entity), and only basic arithmetic
//! and `sqrt` are used: every machine steers the same way.

use std::cell::Cell;
use std::ops::{Add, Mul, Sub};

use integra_kernel::math::Vec3;

/// An agent as steering sees it: where it is and how it goes, across the ground, and how wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Agent {
    pub pos: Vec3,
    pub vel: Vec3,
    pub radius: f32,
}

/// How far to the right what is wanted is turned with someone ahead: the tangent of the angle.
const ASIDE: f32 = 0.2;

/// How soon two that touch are to part, seconds.
const PART: f32 = 0.05;

/// Two directions whose cross product is no more than this are the same, or opposite.
const PARALLEL: f32 = 1e-5;

/// A point or a velocity across the ground.
#[derive(Clone, Copy)]
struct Flat {
    x: f32,
    z: f32,
}

impl Flat {
    fn of(v: Vec3) -> Flat {
        Flat { x: v.x, z: v.z }
    }

    #[inline(always)]
    fn dot(self, o: Flat) -> f32 {
        self.x * o.x + self.z * o.z
    }

    #[inline(always)]
    fn cross(self, o: Flat) -> f32 {
        self.x * o.z - self.z * o.x
    }

    #[inline(always)]
    fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
}

impl Add for Flat {
    type Output = Flat;
    #[inline(always)]
    fn add(self, o: Flat) -> Flat {
        Flat { x: self.x + o.x, z: self.z + o.z }
    }
}

impl Sub for Flat {
    type Output = Flat;
    #[inline(always)]
    fn sub(self, o: Flat) -> Flat {
        Flat { x: self.x - o.x, z: self.z - o.z }
    }
}

impl Mul<f32> for Flat {
    type Output = Flat;
    #[inline(always)]
    fn mul(self, s: f32) -> Flat {
        Flat { x: self.x * s, z: self.z * s }
    }
}

/// The velocities on one side of a line through `at` along `along` (unit length): those the turn
/// from x to z finds from it.
#[derive(Clone, Copy)]
struct Side {
    at: Flat,
    along: Flat,
}

impl Side {
    /// How far past the line `v` lies: none of the side's own is over 0.
    #[inline(always)]
    fn past(&self, v: Flat) -> f32 {
        self.along.cross(self.at - v)
    }

    /// The velocities `me` may take for one `d` off (its square `apart`) that goes at `other`, so
    /// that they come no nearer than `reach` within `horizon`, each doing half. `None` for two in
    /// one place going the same way: nothing says which way to part.
    #[inline(always)]
    fn of(me: Flat, other: Flat, d: Flat, apart: f32, reach: f32, horizon: f32) -> Option<Side> {
        let relative = me - other;
        let clear = apart - reach * reach;
        let end = if clear > 0.0 { horizon } else { PART };
        // From the middle of the cone's round tip.
        let w = relative - d * (1.0 / end);
        let (square, down) = (w.dot(w), w.dot(d));
        let (along, change);
        if clear <= 0.0 || (down < 0.0 && down * down > reach * reach * square) {
            // Out over the tip.
            let length = square.sqrt();
            if !(length > 1e-6) {
                return None;
            }
            let out = w * (1.0 / length);
            along = Flat { x: out.z, z: -out.x };
            change = out * (reach / end - length);
        } else {
            // Out over the nearer of the cone's legs.
            let leg = clear.sqrt();
            let across = d.cross(w);
            let right = across > 0.0 || across == 0.0 && !integra_kernel::fault!("navigation.avoid_passes_left");
            let turn = if right { reach } else { -reach };
            let edge = Flat { x: (d.x * leg - d.z * turn) / apart, z: (d.x * turn + d.z * leg) / apart };
            along = if turn > 0.0 { edge } else { Flat { x: -edge.x, z: -edge.z } };
            change = along * relative.dot(along) - relative;
        }
        Some(Side { at: me + change * 0.5, along })
    }

    /// Where its own line lies in the disc `speed` round no velocity at all and in every one of
    /// `sides`: from and to along it.
    fn within(&self, sides: &[Side], speed: f32) -> Option<(f32, f32)> {
        let middle = self.at.dot(self.along);
        let square = middle * middle + speed * speed - self.at.dot(self.at);
        if !(square >= 0.0) {
            return None;
        }
        let half = square.sqrt();
        let (mut from, mut to) = (-middle - half, -middle + half);
        for o in sides {
            let turn = self.along.cross(o.along);
            let off = o.along.cross(self.at - o.at);
            if turn.abs() <= PARALLEL {
                if off < 0.0 {
                    return None;
                }
                continue;
            }
            let t = off / turn;
            if turn > 0.0 {
                to = if t < to { t } else { to };
            } else {
                from = if t > from { t } else { from };
            }
        }
        (from <= to).then_some((from, to))
    }
}

thread_local! {
    /// The half-planes of one agent after the other, and those of [`least`].
    static SIDES: Cell<[Vec<Side>; 2]> = const { Cell::new([Vec::new(), Vec::new()]) };
}

/// The velocity (across the ground) `me` takes towards `wanted` among `others` (see the module
/// docs), looking `horizon` seconds ahead. With nobody to run into it is `wanted` itself.
pub fn avoid(me: &Agent, wanted: Vec3, others: &[Agent], horizon: f32) -> Vec3 {
    let wanted = wanted.horizontal();
    let (want, own) = (Flat::of(wanted), Flat::of(me.vel));
    let speed = want.length();
    if !(speed > 1e-6) {
        return wanted;
    }
    let [mut sides, mut between] = SIDES.take();
    sides.clear();
    let (mut free, mut ahead) = (true, false);
    for o in others {
        let other = Flat::of(o.vel);
        let reach = me.radius + o.radius;
        let within = reach + (speed + other.length()) * horizon;
        let d = Flat::of(o.pos - me.pos);
        let apart = d.dot(d);
        if !(apart < within * within) {
            continue;
        }
        ahead |= d.dot(want - other) > 0.0;
        if let Some(side) = Side::of(own, other, d, apart, reach, horizon) {
            free &= side.past(want) <= 0.0;
            sides.push(side);
        }
    }
    let way = if free && !ahead {
        wanted
    } else {
        let want = if ahead {
            let turned = Flat { x: want.x - want.z * ASIDE, z: want.x * ASIDE + want.z };
            turned * (1.0 / (1.0 + ASIDE * ASIDE).sqrt())
        } else {
            want
        };
        let way = nearest(&sides, want, speed, &mut between);
        Vec3::new(way.x, 0.0, way.z)
    };
    SIDES.set([sides, between]);
    way
}

/// The velocity nearest `want` (`speed` fast) in every one of `sides`, no faster than `speed`; if
/// there is none, the one [`least`] past them.
fn nearest(sides: &[Side], want: Flat, speed: f32, between: &mut Vec<Side>) -> Flat {
    let mut way = want;
    for (i, side) in sides.iter().enumerate() {
        if !(side.past(way) > 0.0) {
            continue;
        }
        // Nearer than it there is none but on this side's line.
        let Some((from, to)) = side.within(&sides[..i], speed) else {
            return least(sides, i, way, speed, between);
        };
        let t = side.along.dot(want - side.at);
        way = side.at + side.along * if t < from { from } else if t > to { to } else { t };
    }
    way
}

/// The velocity, no faster than `speed`, that is as little past the one of `sides` it is most past
/// as any can be: a linear program of three variables, from side `from` on, the first that `way`
/// (in all before it) could not be brought within.
fn least(sides: &[Side], from: usize, way: Flat, speed: f32, between: &mut Vec<Side>) -> Flat {
    let (mut way, mut worst) = (way, 0.0);
    for (i, side) in sides.iter().enumerate().skip(from) {
        if !(side.past(way) > worst) {
            continue;
        }
        // Where it is no more past each side before than it is past this one.
        between.clear();
        for o in &sides[..i] {
            let turn = side.along.cross(o.along);
            let at = if turn.abs() > PARALLEL {
                side.at + side.along * (o.along.cross(side.at - o.at) / turn)
            } else if side.along.dot(o.along) > 0.0 {
                continue;
            } else {
                (side.at + o.at) * 0.5
            };
            let along = o.along - side.along;
            between.push(Side { at, along: along * (1.0 / along.length()) });
        }
        // As far in as it goes.
        let inward = Flat { x: -side.along.z, z: side.along.x };
        let mut found = Some(inward * speed);
        for (j, b) in between.iter().enumerate() {
            let Some(v) = found else { break };
            if b.past(v) > 0.0 {
                found = b
                    .within(&between[..j], speed)
                    .map(|(from, to)| b.at + b.along * if inward.dot(b.along) > 0.0 { to } else { from });
            }
        }
        // (There is one but for rounding: then it stays as it was.)
        way = found.unwrap_or(way);
        worst = side.past(way);
    }
    way
}
