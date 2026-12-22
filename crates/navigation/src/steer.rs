//! Keeping agents out of each other's way ([`avoid`]): a velocity near the one wanted that meets
//! no neighbour soon.
//!
//! **Sampled reciprocal velocity obstacles.** A fixed fan of candidate velocities round the one
//! wanted ([`FAN`]: the way it wants and turned up to a right angle either way, at its full speed
//! and at half, then standing still) is scored by how far each is from what it wants and how soon,
//! within a horizon, it would meet each neighbour if both went on as they go (a disc of each one's
//! radius, across the ground): a candidate is judged as the velocity halfway between it and the
//! agent's own now, as each of two agents takes half the turning (van den Berg's RVO). The best
//! score wins, ties to the first candidate. Neighbours are taken in the order given (the caller's:
//! by entity), every sum in that order, and only basic arithmetic and `sqrt`: every machine
//! steers the same way.

use integra_kernel::math::Vec3;

/// An agent as steering sees it: where it is and how it goes, across the ground, and how wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Agent {
    pub pos: Vec3,
    pub vel: Vec3,
    pub radius: f32,
}

/// The candidates' turns from the way wanted, as `(cos, sin)` (no sines in the rules' math: the
/// table is written out), each at full speed then half: straight on, then turned a sixteenth, an
/// eighth, three sixteenths and a quarter of a turn, right before left.
pub const FAN: [(f32, f32); 9] = [
    (1.0, 0.0),
    (0.923_879_5, 0.382_683_43),
    (0.923_879_5, -0.382_683_43),
    (0.707_106_77, 0.707_106_77),
    (0.707_106_77, -0.707_106_77),
    (0.382_683_43, 0.923_879_5),
    (0.382_683_43, -0.923_879_5),
    (0.0, 1.0),
    (0.0, -1.0),
];

/// How much a candidate's being slower or turned from the one wanted weighs (per its speed),
/// against meeting a neighbour (the inverse of how soon, in seconds, past what the horizon gives).
const DEVIATION: f32 = 0.35;

/// When, within `horizon` seconds, a disc with another `p` away from it (across), moving at `v`
/// relative to it, comes within `reach` of it: `Some(0)` if already within it, `None` if never within the horizon.
fn meets(p: Vec3, v: Vec3, reach: f32, horizon: f32) -> Option<f32> {
    let c = p.x * p.x + p.z * p.z - reach * reach;
    if c <= 0.0 {
        return Some(0.0);
    }
    let a = v.x * v.x + v.z * v.z;
    let b = p.x * v.x + p.z * v.z;
    if a <= 1e-9 || b <= 0.0 {
        return None;
    }
    let disc = b * b - a * c;
    if disc <= 0.0 {
        return None;
    }
    let t = (b - disc.sqrt()) / a;
    (t <= horizon).then_some(t)
}

/// The velocity (across the ground) `me` takes towards `wanted` among `others` (see the module
/// docs), looking `horizon` seconds ahead. With nobody near it is `wanted` itself.
pub fn avoid(me: &Agent, wanted: Vec3, others: &[Agent], horizon: f32) -> Vec3 {
    let wanted = Vec3::new(wanted.x, 0.0, wanted.z);
    let speed = wanted.length();
    let near: Vec<&Agent> = others
        .iter()
        .filter(|o| {
            let reach = me.radius + o.radius + (speed + o.vel.horizontal().length()) * horizon;
            let d = o.pos - me.pos;
            d.x * d.x + d.z * d.z < reach * reach
        })
        .collect();
    if near.is_empty() || speed <= 1e-6 {
        return wanted;
    }
    let dir = wanted * (1.0 / speed);
    let score = |v: Vec3| {
        let judged = (v + me.vel.horizontal()) * 0.5;
        let mut soonest = horizon;
        for o in &near {
            let p = o.pos - me.pos;
            let closing = judged - o.vel.horizontal();
            if let Some(t) = meets(Vec3::new(p.x, 0.0, p.z), closing, me.radius + o.radius, horizon)
                && t < soonest
            {
                soonest = t;
            }
        }
        let off = (v - wanted).length() / speed;
        let soon = if soonest < horizon { 1.0 / soonest.max(0.05) - 1.0 / horizon } else { 0.0 };
        soon + DEVIATION * off
    };
    let mut best = (score(wanted), wanted);
    for scale in [1.0, 0.5] {
        for &(c, s) in &FAN {
            let turned = Vec3::new(dir.x * c - dir.z * s, 0.0, dir.x * s + dir.z * c) * (speed * scale);
            let sc = score(turned);
            if sc < best.0 || (integra_kernel::fault!("navigation.avoid_ties_to_last") && sc == best.0) {
                best = (sc, turned);
            }
        }
    }
    let still = score(Vec3::ZERO);
    if still < best.0 { Vec3::ZERO } else { best.1 }
}
