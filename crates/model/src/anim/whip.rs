//! A blow running through a body: every part of it on a spring, coupled to its neighbours.
//!
//! The part struck snaps away at once; the shock runs out from it along the body, each part dragging
//! the next, so the head lags the chest and whips after it, the arms trail the shoulders, a tail
//! cracks last; the whole is shoved off its place, sinks into its knees and springs back, passing
//! where it stood and settling. Nothing of the animation underneath stops: what the figure was doing
//! goes on, thrown about, so a telegraph still reads through a run of blows, and each blow adds to
//! what the last left (a mashed string rocks a body further and further, until its muscles hold it:
//! [`Part::spec`](super::bend::Part)'s `reach`, [`WhipSpec::most`]).
//!
//! **The dynamics.** Each part ([`Parts`]) turns off its pose by a rotation vector, pulled back by
//! its own muscles (`frequency`, `damping`), pulled along by the parts it is joined to (`couple`,
//! the lighter by the heavier), and **lashed**: when the joint it hangs from is jerked, its own
//! weight stays behind and it turns about that joint (`lash`: 1, exactly as a loose rod would). The
//! root is a spring of its own: along the ground, and down into the knees.
//!
//! Per figure: [`Whip::hit`] as a blow lands, [`Whip::update`] every frame, then its
//! [`Whip::bend`] laid over the finished pose (`Parts::lay`). Nothing allocates after
//! [`Whip::new`].

use serde::{Deserialize, Serialize};

use super::bend::{Bend, Parts};
use crate::math::{Rigid, V3};

/// Each update is integrated in substeps no longer than this, and no longer a frame than this
/// (seconds).
const SUBSTEP: f32 = 1.0 / 240.0;
const LONGEST_STEP: f32 = 0.1;
/// The fastest a part turns (radians a second).
const FASTEST: f32 = 40.0;
/// At rest: every part and the root closer to its pose, and slower, than these.
const STILL: (f32, f32) = (2e-3, 0.03);

/// How a blow runs through a body. Every field has a default; lengths are of a body at its parts'
/// `scale`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct WhipSpec {
    /// How fast a full blow turns the part it lands on, radians a second.
    pub kick: f32,
    /// How far from where it lands it is still felt (metres), and the least share any part takes.
    pub spread: f32,
    pub floor: f32,
    /// How much a blow off a part's middle turns it about its own length.
    pub twist: f32,
    /// How hard neighbours pull each other along (swings a second), and how that is damped.
    pub couple: f32,
    pub couple_damping: f32,
    /// How much of its weight a part leaves behind as its joint is jerked.
    pub lash: f32,
    /// How fast a full blow shoves the whole along (m/s) and down into its knees (m/s).
    pub shove: f32,
    pub sink: f32,
    /// The root's spring along the ground and up and down: swings a second, damping.
    pub root: [f32; 2],
    pub knees: [f32; 2],
    /// How far the whole is ever shoved (metres).
    pub most: f32,
    /// Seconds of its motion a blow plays at once, so the frame it lands on shows it.
    pub snap: f32,
    /// Seconds a blow takes to come through the part it struck to the whole.
    pub through: f32,
}

impl Default for WhipSpec {
    fn default() -> WhipSpec {
        WhipSpec {
            kick: 13.0,
            spread: 0.34,
            floor: 0.12,
            twist: 0.8,
            couple: 2.6,
            couple_damping: 0.5,
            lash: 0.55,
            shove: 1.5,
            sink: 0.7,
            root: [1.5, 0.8],
            knees: [3.4, 0.6],
            most: 0.55,
            snap: 0.025,
            through: 0.035,
        }
    }
}

/// A blow as a body takes it (model space).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shock {
    /// Where it lands, and which way it goes (unit).
    pub at: V3,
    pub way: V3,
    /// How hard: 1 a full blow, on what it strikes; and how far it moves the whole (a giant is
    /// shoved less than its struck limb is).
    pub power: f32,
    pub shove: f32,
    /// How low it lands on the whole (0: high, its top goes first and its hips after it; 1: at the
    /// hips or under, they go out from under it and its top folds over the blow).
    pub low: f32,
}

/// One figure's whip (see the module docs).
#[derive(Clone, Debug, Default)]
pub struct Whip {
    turns: Vec<V3>,
    rates: Vec<V3>,
    /// Each part's joint's own velocity last substep, from its pose's.
    jerked: Vec<V3>,
    shift: V3,
    velocity: V3,
    /// What of the blows' shove has yet to come through to the whole (m/s), how low they landed, and
    /// what of the root's speed came of blows that carried its top along with it (nothing it leaves
    /// behind).
    coming: V3,
    low: f32,
    led: V3,
    /// This frame's: each part's joint, its middle from it and its end (posed, model space).
    joints: Vec<V3>,
    middles: Vec<V3>,
    ends: Vec<V3>,
    /// Each part's hinge, posed: its axis, and how far it is folded by its pose (radians).
    hinges: Vec<Option<(V3, f32)>>,
}

impl Whip {
    pub fn new(parts: &Parts) -> Whip {
        let n = parts.parts.len();
        Whip {
            turns: vec![V3::ZERO; n],
            rates: vec![V3::ZERO; n],
            jerked: vec![V3::ZERO; n],
            shift: V3::ZERO,
            velocity: V3::ZERO,
            coming: V3::ZERO,
            low: 0.0,
            led: V3::ZERO,
            joints: vec![V3::ZERO; n],
            middles: vec![V3::ZERO; n],
            ends: vec![V3::ZERO; n],
            hinges: vec![None; n],
        }
    }

    /// How far off its pose it is, and how fast the whole moves.
    pub fn bend(&self, out: &mut Bend) {
        out.turns.clone_from(&self.turns);
        out.shift = self.shift;
    }

    pub fn velocity(&self) -> V3 {
        self.velocity
    }

    /// At rest: it is where its pose has it.
    pub fn settled(&self) -> bool {
        self.shift.length() < STILL.0
            && self.velocity.length() < STILL.1
            && self.coming.length() < STILL.1
            && self.turns.iter().all(|t| t.length() < STILL.0)
            && self.rates.iter().all(|r| r.length() < STILL.1 * 4.0)
    }

    /// Where the parts are posed this frame (`animated`: every joint, model space).
    fn read(&mut self, parts: &Parts, animated: &[Rigid]) {
        for (i, p) in parts.parts.iter().enumerate() {
            let j = animated[p.bone];
            self.joints[i] = j.translation;
            self.middles[i] = j.rotation.rotate(p.middle);
            self.ends[i] = j.rotation.rotate(p.end);
            self.hinges[i] = p.hinge.map(|(axis, across, _)| {
                let above = p.parent.map_or(j.rotation, |q| animated[parts.parts[q].bone].rotation);
                let a = above.rotate(axis);
                let (b1, b2) = (above.rotate(across), j.rotation.rotate(across));
                let b2 = (b2 - a * b2.dot(a)).normalize_or(b1);
                (a, b1.cross(b2).dot(a).atan2(b1.dot(b2)))
            });
        }
    }

    /// A blow lands (see the module docs), the figure posed as `animated` (model space).
    pub fn hit(&mut self, shock: &Shock, parts: &Parts, animated: &[Rigid], spec: &WhipSpec) {
        self.read(parts, animated);
        let s = parts.scale;
        let way = shock.way.normalize();
        // A cut coming down (or up) tips a body as far as a level one does.
        let level = V3::new(way.x, 0.0, way.z).normalize_or(way);
        // The nearest point of each part to it, and how much of it each takes.
        let spread = (spec.spread * s).max(0.02);
        let mut nearest = f32::MAX;
        let mut felt = [(0.0f32, V3::ZERO); 64];
        for (i, slot) in felt.iter_mut().enumerate().take(parts.parts.len()) {
            let e = self.ends[i];
            let to = shock.at - self.joints[i] - self.shift;
            let t = (to.dot(e) / e.dot(e).max(1e-6)).clamp(0.0, 1.0);
            let near = e * t;
            let d = (to - near).length();
            nearest = nearest.min(d);
            *slot = (d, to);
        }
        for (i, p) in parts.parts.iter().enumerate().take(64) {
            let (d, to) = felt[i];
            // From the nearest part out: a blow lands on something wherever its point is put.
            let d = d - nearest;
            let share = spec.floor + (1.0 - spec.floor) * (-d * d / (2.0 * spread * spread)).exp();
            let along = self.ends[i].normalize_or(V3::Y);
            let tip = along.cross(way.lerp(level, 0.7).normalize_or(way));
            // Off its middle line, it turns about its own length too.
            let off = to - along * to.dot(along);
            let turn = (off.cross(way).dot(along) / (0.16 * s)).clamp(-1.0, 1.0);
            let kick = (tip + along * (turn * spec.twist)) * (spec.kick * shock.power * share * p.spec.weight);
            self.rates[i] += kick;
            // What it struck goes with the blow; only what is further off is jerked by it.
            let now = match p.parent {
                Some(q) => self.jerked[q] + self.rates[q].cross(self.joints[i] - self.joints[q]),
                None => self.velocity - self.led,
            };
            self.jerked[i] = self.jerked[i].lerp(now, share);
        }
        self.low = shock.low.clamp(0.0, 1.0);
        self.coming += level * (spec.shove * s * shock.shove);
        // Up it lifts it, down it drives it into its knees.
        let up = way.y * if way.y > 0.0 { 1.4 * spec.shove } else { 1.6 * spec.sink } - spec.sink;
        // (Lying along the ground it has no knees to sink into.)
        self.coming.y += if parts.legs.is_empty() { up.max(0.0) } else { up } * s * shock.shove;
        self.run(spec.snap, V3::ZERO, parts, spec);
    }

    /// `dt` seconds on, the figure posed as `animated`, pulled along by `pull` (m/s², model space: a
    /// wire drawn tight on it).
    pub fn update(&mut self, dt: f32, pull: V3, parts: &Parts, animated: &[Rigid], spec: &WhipSpec) {
        if self.settled() && pull == V3::ZERO {
            self.rest();
            return;
        }
        self.read(parts, animated);
        self.run(dt.clamp(0.0, LONGEST_STEP), pull, parts, spec);
    }

    /// Back in its pose at once.
    pub fn rest(&mut self) {
        for v in self.turns.iter_mut().chain(&mut self.rates).chain(&mut self.jerked) {
            *v = V3::ZERO;
        }
        self.shift = V3::ZERO;
        self.velocity = V3::ZERO;
        self.coming = V3::ZERO;
        self.led = V3::ZERO;
    }

    fn run(&mut self, dt: f32, pull: V3, parts: &Parts, spec: &WhipSpec) {
        if dt <= 0.0 {
            return;
        }
        let steps = (dt / SUBSTEP).ceil().max(1.0);
        let h = dt / steps;
        for _ in 0..steps as usize {
            self.substep(h, pull, parts, spec);
        }
    }

    fn substep(&mut self, h: f32, pull: V3, parts: &Parts, spec: &WhipSpec) {
        const TAU: f32 = std::f32::consts::TAU;
        let s = parts.scale;
        // The whole, off its place, the blow coming through to it.
        let through = self.coming * integra_math::ease::approach(h, spec.through);
        self.coming = self.coming - through;
        self.velocity += through;
        self.led += through * (1.0 - self.low);
        let spring = |x: f32, v: f32, [hz, damping]: [f32; 2]| {
            let w = TAU * hz;
            v - (x * w * w + v * 2.0 * damping * w) * h
        };
        self.velocity.x = spring(self.shift.x, self.velocity.x, spec.root) + pull.x * h;
        self.velocity.z = spring(self.shift.z, self.velocity.z, spec.root) + pull.z * h;
        self.velocity.y = spring(self.shift.y, self.velocity.y, spec.knees) + pull.y * h;
        self.shift += self.velocity * h;
        let across = V3::new(self.shift.x, 0.0, self.shift.z);
        let most = spec.most * s;
        if across.length() > most {
            let out = across.normalize();
            self.shift = out * most + V3::new(0.0, self.shift.y, 0.0);
            self.velocity = self.velocity - out * self.velocity.dot(out).max(0.0);
        }
        // Never more than a deep bend of the knees.
        let deep = -0.24 * s;
        if self.shift.y < deep {
            self.shift.y = deep;
            self.velocity.y = self.velocity.y.max(0.0);
        }
        // Neighbours pulling each other along.
        let c = TAU * spec.couple;
        let (ck, cd) = (c * c, 2.0 * spec.couple_damping * c);
        for i in 0..parts.parts.len() {
            let Some(p) = parts.parts[i].parent else { continue };
            let (mi, mp) = (parts.parts[i].spec.mass.max(1e-3), parts.parts[p].spec.mass.max(1e-3));
            let force = (self.turns[p] - self.turns[i]) * ck + (self.rates[p] - self.rates[i]) * cd;
            self.rates[i] += force * (h * mp / (mi + mp));
            self.rates[p] += force * (-h * mi / (mi + mp));
        }
        for i in 0..parts.parts.len() {
            let part = &parts.parts[i];
            // Its own muscles.
            let w = TAU * part.spec.frequency;
            let pull = self.turns[i] * (w * w) + self.rates[i] * (2.0 * part.spec.damping * w);
            let mut rate = self.rates[i] - pull * h;
            // Its joint jerked from under it: its weight stays behind.
            let jerked = match part.parent {
                Some(p) => self.jerked[p] + self.rates[p].cross(self.joints[i] - self.joints[p]),
                None => self.velocity - self.led,
            };
            let change = jerked - self.jerked[i];
            self.jerked[i] = jerked;
            let m = self.middles[i];
            rate = rate - m.cross(change) * (spec.lash * part.spec.lash / m.dot(m).max(1e-4));
            let fast = rate.length();
            if fast > FASTEST {
                rate = rate * (FASTEST / fast);
            }
            let mut turn = self.turns[i] + rate * h;
            // Held to what it hangs from.
            let base = part.parent.map_or(V3::ZERO, |p| self.turns[p]);
            let base_rate = part.parent.map_or(V3::ZERO, |p| self.rates[p]);
            let mut rel = turn - base;
            if let (Some((axis, folded)), Some((_, _, range))) = (self.hinges[i], part.hinge) {
                // A hinge folds; anything else of it goes with what it hangs from.
                let fold = rel.dot(axis);
                let held = fold.clamp((range[0] - folded).min(0.0), (range[1] - folded).max(0.0));
                let slide = rel - axis * fold;
                rel = axis * held + slide * 0.2;
                let r = rate - base_rate;
                let own = r.dot(axis);
                let own = if fold == held { own } else { 0.0 };
                rate = base_rate + axis * own + (r - axis * r.dot(axis)) * 0.2;
                turn = base + rel;
            }
            let reach = part.spec.reach.to_radians();
            let far = rel.length();
            if far > reach {
                let out = rel * (1.0 / far);
                turn = base + out * reach;
                let away = (rate - base_rate).dot(out).max(0.0);
                rate = rate - out * away;
            }
            self.turns[i] = turn;
            self.rates[i] = rate;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::bend::tests::parts;
    use super::*;
    use crate::pose::Pose;

    const DT: f32 = 1.0 / 60.0;

    fn struck(power: f32) -> (Parts, Vec<Rigid>, Whip) {
        let (skeleton, parts) = parts();
        let mut animated = Vec::new();
        parts.joints(&Pose::rest(&skeleton), &mut animated);
        let mut whip = Whip::new(&parts);
        let head = animated[skeleton.find("head").unwrap()].translation;
        let shock = Shock { at: head, way: V3::new(0.0, 0.0, -1.0), power, shove: power, low: 0.0 };
        whip.hit(&shock, &parts, &animated, &WhipSpec::default());
        (parts, animated, whip)
    }

    /// The frame it lands on shows it, the head first; then the shock runs down the body, and it
    /// all comes back.
    #[test]
    fn it_snaps_at_once_runs_through_the_body_and_settles() {
        let spec = WhipSpec::default();
        let (parts, animated, mut whip) = struck(1.0);
        let of = |name: &str| parts.find(name).unwrap();
        let at_once = whip.turns[of("head")].length();
        assert!(at_once > 0.08, "the head turned {at_once} on the frame it was struck");
        assert!(whip.turns[of("tail")].length() < 0.5 * at_once, "the tail has yet to feel it");
        let mut peak = vec![0.0f32; parts.parts.len()];
        let mut when = vec![0; parts.parts.len()];
        for frame in 0..180 {
            whip.update(DT, V3::ZERO, &parts, &animated, &spec);
            for (i, t) in whip.turns.iter().enumerate() {
                assert!(t.length().is_finite() && t.length() < 2.5, "{}: {t:?}", parts.parts[i].name);
                if t.length() > peak[i] {
                    (peak[i], when[i]) = (t.length(), frame);
                }
            }
        }
        // Struck in the head, front to back: its shoulders, its hips, the ends of its hind legs.
        let along = [of("chest"), of("hips"), of("hock.l")].map(|i| when[i]);
        assert!(along[0] < along[1] && along[1] < along[2], "{along:?} of {when:?}");
        assert!(whip.settled(), "still moving three seconds on: {:?} {:?}", whip.shift, whip.turns);
    }

    /// Harder blows throw it further, and blow on blow never past its limits.
    #[test]
    fn blows_add_up_within_its_reach() {
        let spec = WhipSpec::default();
        let far = |power: f32| {
            let (parts, animated, mut whip) = struck(power);
            let mut far = 0.0f32;
            for _ in 0..30 {
                whip.update(DT, V3::ZERO, &parts, &animated, &spec);
                far = far.max(whip.turns[parts.find("head").unwrap()].length());
            }
            far
        };
        assert!(far(0.4) < far(0.8) && far(0.8) < far(1.6), "{} {} {}", far(0.4), far(0.8), far(1.6));
        let (parts, animated, mut whip) = struck(1.0);
        for _ in 0..40 {
            let shock =
                Shock { at: V3::new(0.1, 0.8, 0.5), way: V3::new(0.3, 0.1, -1.0), power: 2.0, shove: 2.0, low: 0.5 };
            whip.hit(&shock, &parts, &animated, &spec);
            for _ in 0..4 {
                whip.update(DT, V3::ZERO, &parts, &animated, &spec);
            }
            let flat = V3::new(whip.shift.x, 0.0, whip.shift.z).length();
            assert!(flat <= spec.most * parts.scale + 1e-3, "shoved {flat}");
            for (i, p) in parts.parts.iter().enumerate() {
                let base = p.parent.map_or(V3::ZERO, |q| whip.turns[q]);
                assert!((whip.turns[i] - base).length() < p.spec.reach.to_radians() + 0.3, "{}", p.name);
            }
        }
    }
}
