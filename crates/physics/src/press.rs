//! Whoever stands in the way of a big creature, pressed aside ([`press`]): the push a compound body
//! (`integra_spatial::Compound`) gives an upright one it touches.
//!
//! A creature walks, turns, rears and lands as its own rules have it; whoever it meets gives way.
//! Two motions get someone into it, and each is answered as what it is:
//!
//! - **their own** (a run at it, a dodge into it, a fall onto its back): what of their step went
//!   into it is taken back, however fast it was, and what of their velocity goes into it is taken
//!   out, so they slide round it as along a wall that has no crook to catch them in (whoever is on
//!   their feet meets the line drawn tight round its parts, [`Compound::way_out`]);
//! - **its own**: they are moved out over the ground, the shortest way, by at most
//!   [`Shove::speed`]: a shove, never a teleport. Someone deep in it goes out over a few ticks.
//!
//! Nobody is left under it either: whoever stands where a raised chest would stop their jump
//! ([`Shove::headroom`]) goes out as if they stood in it, and whoever rises beside it is moved
//! aside, never held down.
//!
//! Something faster than a shove (a leap coming down, a charge) would be over them before it had
//! pushed them clear, so it begins sooner ([`Shove::lead`]): where it goes on as it goes now,
//! whoever it would be over is moved at the rate that has them clear as it comes. Something slower
//! moves nobody before it touches them.
//!
//! The push is a move the caller makes through its own solids ([`move_character`]
//! (crate::move_character) with [`Pressed::by`] as the step), so nobody goes through a wall; what
//! the wall kept them from is the creature's to give ([`Pressed::by`] less how far they went).

use integra_kernel::math::Vec3;
use integra_spatial::compound::{Compound, Upright};

/// How hard a creature presses whoever is in its way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shove {
    pub dt: f32,
    /// The most it moves anyone, metres a second.
    pub speed: f32,
    /// How many ticks ahead of itself something faster than that begins.
    pub lead: u32,
    /// How much room it leaves over the head of whoever stands (metres): as high as a jump has to
    /// take them.
    pub headroom: f32,
}

/// What [`press`] does to someone this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pressed {
    /// How they are moved: their own step into it taken back, then the shove.
    pub by: Vec3,
    /// The shove alone: over the ground, at most [`Shove::speed`] for one tick.
    pub shove: Vec3,
    /// Their velocity, without what of it went into the creature.
    pub vel: Vec3,
}

/// Whoever a creature may press ([`press`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walker {
    pub at: Upright,
    pub vel: Vec3,
    /// On their feet: they are only ever moved over the ground, never lifted off it.
    pub stands: bool,
}

/// How a creature that is `body` now, moving at `travel`, presses `walker` this tick (after both
/// moved), if it does. Right over or under its middle line, where every way out is as short, they go
/// the way they are going, or towards `lean`.
pub fn press(walker: &Walker, body: &Compound, travel: Vec3, lean: Vec3, shove: &Shove) -> Option<Pressed> {
    let vel = walker.vel;
    let stands = walker.stands && !integra_kernel::fault!("physics.press_forgets_headroom");
    let who = &if stands { walker.at.taller(shove.headroom) } else { walker.at };
    let step = shove.speed * shove.dt;
    let lean = if vel.horizontal().length_squared() > 1.0 { vel } else { lean };
    let touch = if walker.stands { None } else { body.contact(who) };
    if walker.stands || touch.is_some_and(|t| vel.y > 0.0 && t.normal.y < 0.0) {
        let out = body.way_out(who, lean);
        let far = out.length();
        if far > 0.0 {
            let way = out * (1.0 / far);
            let into = (travel.dot(way).min(0.0) - vel.dot(way)).max(0.0);
            let back = far.min(into * shove.dt);
            let shoved =
                way * (far - back).min(if integra_kernel::fault!("physics.shove_has_no_limit") { far } else { step });
            return Some(Pressed { by: way * back + shoved, shove: shoved, vel: vel + way * into });
        }
    } else if let Some(touch) = touch {
        // What of their own step went into it (less than it gives way by, where it recedes).
        let gives = travel.dot(touch.normal).min(0.0);
        let into = (gives - vel.dot(touch.normal)).max(0.0);
        let back = touch.normal * touch.depth.min(into * shove.dt);
        let at = Upright { centre: who.centre + back, ..*who };
        let shoved = clipped(body.way_out(&at, lean), step);
        return Some(Pressed { by: back + shoved, shove: shoved, vel: vel + touch.normal * into });
    }
    // Not on them yet: only what is faster than a shove begins now.
    if travel.length_squared() * 4.0 <= shove.speed * shove.speed {
        return None;
    }
    // As they go now (they may be out of its way by themselves), but for what of it is towards it:
    // that is theirs to answer for as they touch it.
    let ahead = travel.horizontal().normalize_or_zero();
    let theirs = vel.horizontal();
    let closing = travel - (theirs - ahead * theirs.dot(ahead).min(0.0));
    let mut most: Option<(f32, Vec3)> = None;
    for part in 1..=LOOKS {
        let ticks = (shove.lead * part / LOOKS) as f32;
        let coming = body.translated(closing * (shove.dt * ticks));
        let out = coming.way_out(who, lean);
        let (far, rate) = (out.length(), out.length() / ticks.max(1.0));
        // Later is soon enough for what half a shove will have cleared by then.
        if far > step * ticks * 0.5 && most.is_none_or(|(r, _)| rate > r) {
            most = Some((rate, out * (rate.min(step) / far)));
            if rate >= step {
                break;
            }
        }
    }
    most.map(|(_, by)| Pressed { by, shove: by, vel })
}

/// How many times ahead of itself something fast is looked at, up to [`Shove::lead`] ticks.
const LOOKS: u32 = 3;

/// `by`, no longer than `most`.
fn clipped(by: Vec3, most: f32) -> Vec3 {
    let far = by.length();
    if far > most { by * (most / far) } else { by }
}

#[cfg(test)]
mod tests {
    use super::*;
    use integra_spatial::compound::Part;

    const SHOVE: Shove = Shove { dt: 1.0 / 60.0, speed: 9.0, lead: 12, headroom: 1.0 };

    fn who(x: f32, y: f32, z: f32) -> Upright {
        Upright { centre: Vec3::new(x, y, z), reach: 0.55, radius: 0.35 }
    }

    fn walker(at: Upright, vel: Vec3, stands: bool) -> Walker {
        Walker { at, vel, stands }
    }

    /// A trunk 3 m long along Z, 0.7 thick either way, a metre and a half up.
    fn trunk() -> Compound {
        Compound::new(&[Part { from: Vec3::new(0.0, 1.2, -1.5), to: Vec3::new(0.0, 1.2, 1.5), radius: 0.7 }])
    }

    #[test]
    fn whoever_runs_at_it_stops_at_its_side_and_keeps_what_goes_along_it() {
        let mut at = who(3.0, 0.9, 0.0);
        let mut vel = Vec3::new(-9.0, 0.0, 3.0);
        for _ in 0..25 {
            at.centre += vel * SHOVE.dt;
            if let Some(p) = press(&walker(at, vel, true), &trunk(), Vec3::ZERO, Vec3::ZERO, &SHOVE) {
                assert!(p.shove.length() < 0.02, "it stands still: nobody is shoved ({:?})", p.shove);
                at.centre += p.by;
                vel = p.vel;
            }
        }
        assert!((at.centre.x - 1.05).abs() < 0.03, "at its side: {:?}", at.centre);
        assert!(vel.x.abs() < 1e-3 && (vel.z - 3.0).abs() < 1e-3, "along it as fast as before: {vel:?}");
    }

    #[test]
    fn whoever_is_deep_in_it_goes_out_at_a_shove_and_never_faster() {
        let mut at = who(0.2, 0.9, 0.3);
        let mut ticks = 0;
        while let Some(p) = press(&walker(at, Vec3::ZERO, true), &trunk(), Vec3::ZERO, Vec3::ZERO, &SHOVE) {
            assert!(p.by.length() <= SHOVE.speed * SHOVE.dt + 1e-5 && p.by.y == 0.0);
            at.centre += p.by;
            ticks += 1;
            assert!(ticks < 10, "still in it at {:?}", at.centre);
        }
        assert!(at.centre.x > 1.0, "out the nearer side: {:?}", at.centre);
    }

    #[test]
    fn what_comes_down_faster_than_a_shove_begins_before_it_lands() {
        // Falling on someone at 14 m/s: they are out from under it as it comes.
        let mut at = who(0.1, 0.9, 0.0);
        let mut body = trunk().translated(Vec3::UP * 4.0);
        let fall = Vec3::new(0.0, -14.0, 0.0);
        let (mut inside, mut longest) = (0, 0);
        while body.bounds().min.y > 0.5 {
            body = body.translated(fall * SHOVE.dt);
            if let Some(p) = press(&walker(at, Vec3::ZERO, true), &body, fall, Vec3::ZERO, &SHOVE) {
                assert!(p.by.length() <= SHOVE.speed * SHOVE.dt + 1e-5);
                at.centre += p.by;
            }
            inside = if body.contact(&at).is_some_and(|o| o.depth > 0.1) { inside + 1 } else { 0 };
            longest = longest.max(inside);
        }
        assert!(longest <= 2, "{longest} ticks under it");
        // What only walks by presses nobody it does not touch.
        let near = who(1.2, 0.9, 0.0);
        assert_eq!(
            press(&walker(near, Vec3::ZERO, true), &trunk(), Vec3::new(0.0, 0.0, 3.0), Vec3::ZERO, &SHOVE),
            None
        );
    }

    #[test]
    fn nobody_is_left_under_it_and_a_jump_beside_it_is_never_held_down() {
        // Reared: its trunk's underside half a metre over their head.
        let reared = trunk().translated(Vec3::UP * 2.0);
        let mut at = who(0.3, 0.9, 0.0);
        while let Some(p) = press(&walker(at, Vec3::ZERO, true), &reared, Vec3::ZERO, Vec3::ZERO, &SHOVE) {
            assert!(p.by.y == 0.0 && p.by.length() <= SHOVE.speed * SHOVE.dt + 1e-5);
            at.centre += p.by;
        }
        assert!(at.centre.x > 0.7, "out from under it: {:?}", at.centre);
        // One already rising into its flank from below keeps the whole of their jump.
        let up = Vec3::new(0.0, 12.0, 0.0);
        let p = press(&walker(who(0.8, 2.0, 0.0), up, false), &reared, Vec3::ZERO, Vec3::ZERO, &SHOVE).unwrap();
        assert!(p.vel == up && p.by.y == 0.0 && p.by.x > 0.0, "{p:?}");
    }

    #[test]
    fn whoever_falls_onto_its_back_slides_off_over_its_side() {
        let mut at = who(0.05, 3.5, 0.0);
        let mut vel = Vec3::ZERO;
        let mut lowest = f32::INFINITY;
        for _ in 0..90 {
            vel.y -= 22.0 * SHOVE.dt;
            at.centre += vel * SHOVE.dt;
            if at.centre.y < 0.9 {
                break;
            }
            if let Some(p) = press(&walker(at, vel, false), &trunk(), Vec3::ZERO, Vec3::ZERO, &SHOVE) {
                at.centre += p.by;
                vel = p.vel;
                lowest = lowest.min(trunk().distance_to(at.centre - Vec3::UP * at.reach));
            }
        }
        assert!(at.centre.y < 0.9 && at.centre.x > 1.0, "down beside it: {:?}", at.centre);
        assert!(lowest > 0.15, "never in it: {lowest}");
    }

    /// A beast's head between its two hands on the ground, its trunk behind them.
    fn crouched() -> Compound {
        let part = |from: [f32; 3], to: [f32; 3], radius| Part {
            from: Vec3::from_array(from),
            to: Vec3::from_array(to),
            radius,
        };
        Compound::new(&[
            part([0.0, 1.4, 0.7], [0.0, 1.5, 1.0], 0.36),
            part([0.0, 0.9, -0.5], [0.0, 1.2, 0.3], 0.5),
            part([0.6, 1.1, 0.3], [0.7, 0.4, 1.1], 0.28),
            part([-0.6, 1.1, 0.3], [-0.7, 0.4, 1.1], 0.28),
        ])
    }

    #[test]
    fn whoever_runs_at_it_from_anywhere_slides_round_it_and_is_caught_in_no_crook() {
        let body = crouched();
        let mut runs = 0;
        for turn in 0..32 {
            let a = turn as f32 / 32.0 * std::f32::consts::TAU;
            let way = Vec3::new(integra_kernel::math::sin(a), 0.0, integra_kernel::math::cos(a));
            let side = Vec3::new(way.z, 0.0, -way.x);
            for off in [-0.9f32, -0.6, -0.3, 0.3, 0.6, 0.9] {
                let mut at = Upright { centre: way * -4.0 + side * off + Vec3::UP * 0.9, reach: 0.55, radius: 0.35 };
                let (mut vel, mut still, mut out, mut met) = (way * 7.0, 0, Vec3::ZERO, false);
                for _ in 0..150 {
                    // Back up to a run, as feet have it.
                    let short = way * 7.0 - vel;
                    vel += short * (1.1 / short.length().max(1.1));
                    let was = at.centre;
                    at.centre += vel * SHOVE.dt;
                    if let Some(p) = press(&walker(at, vel, true), &body, Vec3::ZERO, at.centre, &SHOVE) {
                        at.centre += p.by;
                        (vel, out, met) = (p.vel, p.by.normalize_or_zero(), true);
                    }
                    still = if (at.centre - was).length() < 1e-3 { still + 1 } else { 0 };
                }
                runs += u32::from(met);
                // Only whoever runs square at a side of it stops there.
                assert!(
                    still == 0 || out.dot(way) < -0.999,
                    "caught at {:?}, running {way:?}, let out {out:?}",
                    at.centre
                );
            }
        }
        assert!(runs > 150, "{runs}");
    }
}
