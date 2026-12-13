//! Climbing: a box body holding on to the upright faces of solids ([`climb`]), up a wall, along it
//! towards where it is going, over the top (onto what is up there, or vaulting a top too narrow to
//! stand on), and letting go when there is nothing left to hold, something overhead, or its goal is
//! below and away.
//!
//! **What it holds on to.** The faces flush with the wall's plane (within [`FLUSH`]) under its
//! middle across the wall (within [`OVERHANG`] of either side of a face), from its feet to its head,
//! and the faces stacked on them up to eight deep: how high the wall goes. Solids are asked only
//! for the region a face can lie in ([`REACH`] off the plane, [`SIDE`] either side of its middle),
//! as boxes, in the order the caller's list has them.
//!
//! A wall is one an axis faces (a box's side): its normal is `±x` or `±z`. The algorithm reads no
//! world: the caller says what boxes meet a region and whether a box is blocked.

use crate::Body;
use integra_kernel::math::{Aabb, Vec3};

/// How far from the wall's plane a face it holds on to may be, metres.
pub const FLUSH: f32 = 0.08;
/// How far past a face's side its middle may be and still hold on, metres.
pub const OVERHANG: f32 = 0.3;
/// How far from the wall's plane, either way, solids are asked for faces (more than [`FLUSH`]).
pub const REACH: f32 = 0.1;
/// How far either side of its middle solids are asked for faces (more than [`OVERHANG`]).
pub const SIDE: f32 = 0.31;

/// How a body climbs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Climber {
    /// How fast it goes up, and along the wall, m/s.
    pub rise: f32,
    pub side: f32,
    /// The tick, seconds.
    pub dt: f32,
    /// How fast it pulls itself onto a top it climbed over, m/s.
    pub mantle: f32,
    /// How it leaves a top too narrow to stand on: out from the wall and up, m/s.
    pub vault: (f32, f32),
}

/// What a tick on a wall came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Climbed {
    /// Still on it.
    Holding,
    /// Over the top and onto it, on its feet ([`Body::GROUNDED`]), pulling itself on.
    Mantled,
    /// Over a top with no room on it, in the air.
    Vaulted,
    /// Off it, in the air: pushed off at the speed given (out from the wall, and up 0.6 of it).
    LetGo(f32),
}

/// Off the wall facing `n`, pushing off it at `push` m/s.
fn let_go(body: &mut Body, n: Vec3, push: f32) -> Climbed {
    body.flags &= !Body::GROUNDED;
    body.vel = n * push + Vec3::UP * (push * 0.6);
    Climbed::LetGo(push)
}

/// One tick of `body` on the wall facing `n` (out of the wall, along an axis), bound for `goal`
/// (see the module docs). `faces` gives the boxes of the solids meeting a region, in order;
/// `blocked` whether a box is in a solid.
pub fn climb(
    body: &mut Body,
    n: Vec3,
    goal: Vec3,
    climber: &Climber,
    faces: impl Fn(&Aabb) -> Vec<Aabb>,
    blocked: impl Fn(&Aabb) -> bool,
) -> Climbed {
    let axis = if n.x != 0.0 { 0 } else { 2 };
    let lat = 2 - axis;
    let sign = n.axis(axis);
    let plane = body.pos.axis(axis) - sign * body.half.axis(axis);
    let feet = body.pos.y - body.half.y;
    let head = body.pos.y + body.half.y;
    let on_face_at = |b: &Aabb, l: f32| {
        let face = if sign > 0.0 { b.max.axis(axis) } else { b.min.axis(axis) };
        (face - plane).abs() < FLUSH && l >= b.min.axis(lat) - OVERHANG && l <= b.max.axis(lat) + OVERHANG
    };
    let l = body.pos.axis(lat);
    let face = |lat_at: f32, low: f32, high: f32| {
        let mut region = Aabb { min: Vec3::new(0.0, low, 0.0), max: Vec3::new(0.0, high, 0.0) };
        region.min.set_axis(axis, plane - REACH);
        region.max.set_axis(axis, plane + REACH);
        region.min.set_axis(lat, lat_at - SIDE);
        region.max.set_axis(lat, lat_at + SIDE);
        faces(&region)
    };
    let mut top: Option<f32> = None;
    for b in face(l, feet - 0.05, head).iter().filter(|b| on_face_at(b, l) && b.max.y > feet - 0.05 && b.min.y < head) {
        top = Some(top.map_or(b.max.y, |t| t.max(b.max.y)));
    }
    let Some(mut top) = top else { return let_go(body, n, 0.0) };
    for _ in 0..8 {
        let next = face(l, top, top + 0.05)
            .iter()
            .filter(|b| on_face_at(b, l) && b.min.y <= top + 0.05 && b.max.y > top)
            .map(|b| b.max.y)
            .fold(top, f32::max);
        if next <= top {
            break;
        }
        top = next;
    }
    let away = (goal - body.pos).dot(n);
    if goal.y < feet - 0.5 && away > 1.5 {
        // Its goal is below and away: it springs off the wall towards it.
        return let_go(body, n, 4.0);
    }
    let along = Vec3::new(n.z, 0.0, -n.x);
    let sideways = ((goal - body.pos).dot(along)).clamp(-1.0, 1.0) * climber.side;
    let next = body.pos + Vec3::UP * (climber.rise * climber.dt) + along * (sideways * climber.dt);
    if next.y - body.half.y >= top - 0.1 {
        // Over the top: onto it if there is room, else over it, from where it is, its feet just
        // clear of the top (its walking takes it the rest of the way).
        let mut up = body.pos;
        up.y = top + body.half.y + 1e-3;
        let mut onto = body.pos - n * (body.half.axis(axis) + 0.45);
        onto.y = up.y;
        let room = |at: Vec3| !blocked(&Aabb::from_center(at, body.half));
        if room(up) && room(onto) {
            body.pos = up;
            body.vel = -n * climber.mantle;
            body.flags |= Body::GROUNDED;
            return Climbed::Mantled;
        }
        body.pos.y = top + body.half.y + 0.05;
        body.vel = -n * climber.vault.0 + Vec3::UP * climber.vault.1;
        body.flags &= !Body::GROUNDED;
        return Climbed::Vaulted;
    }
    if blocked(&Aabb::from_center(next, body.half)) {
        // Something overhead (an eave): it lets go.
        return let_go(body, n, 3.0);
    }
    let held = face(next.axis(lat), feet, head)
        .iter()
        .any(|b| on_face_at(b, next.axis(lat)) && b.max.y > feet && b.min.y < head);
    let sideways = if held { sideways } else { 0.0 };
    body.vel = Vec3::UP * climber.rise + along * sideways;
    body.pos = body.pos + Vec3::UP * (climber.rise * climber.dt) + along * (sideways * climber.dt);
    body.flags |= Body::GROUNDED;
    Climbed::Holding
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIMBER: Climber = Climber { rise: 7.5, side: 3.75, dt: 1.0 / 60.0, mantle: 3.5, vault: (5.5, 6.5) };

    #[test]
    fn a_body_climbs_a_wall_and_pulls_itself_onto_its_top() {
        // A block 4 m high, its face at x = 1 facing -x; the body against it.
        let block = Aabb { min: Vec3::new(1.0, 0.0, -3.0), max: Vec3::new(5.0, 4.0, 3.0) };
        let faces =
            |r: &Aabb| if block.overlaps(r) || block.distance_to(r.center()) < 0.5 { vec![block] } else { vec![] };
        let blocked = |b: &Aabb| block.overlaps(b);
        let mut body =
            Body { pos: Vec3::new(0.5, 1.0, 0.0), vel: Vec3::ZERO, half: Vec3::new(0.5, 1.0, 0.5), flags: 0 };
        let goal = Vec3::new(3.0, 5.0, 0.0);
        let mut ticks = 0;
        let end = loop {
            let c = climb(&mut body, Vec3::new(-1.0, 0.0, 0.0), goal, &CLIMBER, faces, blocked);
            ticks += 1;
            if c != Climbed::Holding || ticks > 200 {
                break c;
            }
        };
        assert_eq!(end, Climbed::Mantled, "after {ticks} ticks at {body:?}");
        assert!(body.pos.y - body.half.y >= 4.0 && body.grounded());
        // With nothing to hold, it lets go.
        let mut off = Body { pos: Vec3::new(-3.0, 1.0, 0.0), ..body };
        assert_eq!(climb(&mut off, Vec3::new(-1.0, 0.0, 0.0), goal, &CLIMBER, faces, blocked), Climbed::LetGo(0.0));
    }
}
