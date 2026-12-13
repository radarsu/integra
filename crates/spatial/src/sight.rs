//! Lines of sight through a world ([`Sightlines`]): what stands between two points, gathered once
//! (a tick's, a frame's) and asked any number of times, and whether eyes make out a box
//! ([`Sightlines::sees`]). No policy: who sees together, what is hidden from whom and what a warp
//! or stealth does are the game's.
//!
//! **What stops a line**, cheapest first:
//!
//! - **Solids** ([`Solid`]: a [`HullIndex`], a town's pieces): exact hulls, the line's ends not
//!   counting within [`Rules::margin`] (an eye on a wall's face is not behind it), no grazing.
//! - **The ground** ([`Relief`]): a line that goes under a heightfield further than
//!   [`Rules::touching`] from either end meets it there, unless the ground was dug out where it
//!   goes under (asked a little past that point and further in, [`Rules::probe`]); matter shaped over the land
//!   (stamped, built, filled) is asked of the line as a whole.
//! - **Cover** ([`Cover`]: the cores of trunks and boulders): further than `touching` from either
//!   end.
//! - **Veils** ([`Veil`]: smoke, opaque clouds): only where a line passes through at least
//!   [`Rules::depth`] of them, further than `touching` from either end.
//!
//! **Asked once.** A [`Sightlines`] made [`Sightlines::remembering`] keeps every line it was asked
//! about (by its ends, to the bit): within a tick the same eyes looking at the same target (a
//! monster asking whether it makes out its quarry as it tempers, picks and strikes) pay once.
//!
//! **Where eyes look** ([`sight_points`]): a box is seen while a clear line runs to its centre,
//! its top or its bottom (each 0.8 of its half height out), so a head over a low wall is seen.
//! [`Sightlines::sees_ahead`] also sees what eyes would see if they and the box went on moving
//! as they move for a moment: what is about to round a corner is seen as it does.

use crate::{HullIndex, Segment};
use integra_kernel::math::{Aabb, Vec3};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// How lines are judged (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules {
    /// The sliver at either end of a line that solids do not stop, metres.
    pub margin: f32,
    /// How near either end the ground, cover and veils do not count, metres; two points this
    /// near each other (twice it) always see each other past them.
    pub touching: f32,
    /// How far past where a line goes under the heightfield the ground is asked whether it is
    /// still there, metres (and [`PROBES`] times as far: dug out, it hides nothing, but a grazing
    /// line may lie under the heightfield a little before it is inside the matter under it).
    pub probe: f32,
    /// How deep through a veil a line must pass for the veil to stop it, metres.
    pub depth: f32,
}

/// The multiples of [`Rules::probe`] past where a line goes under the heightfield at which the
/// ground is asked whether it is still there: it is if it is at any of them.
pub const PROBES: [f32; 3] = [1.0, 2.0, 4.0];

/// Exact solids a line is tested against.
pub trait Solid: Send + Sync {
    /// Whether `line` passes through none of them.
    fn clear(&self, line: &Segment) -> bool;
}

impl Solid for HullIndex {
    fn clear(&self, line: &Segment) -> bool {
        HullIndex::clear(self, line)
    }
}

/// The ground under everything: a heightfield, and matter dug out of it or shaped over it.
pub trait Relief: Send + Sync {
    /// How far along `dir` (unit) from `start`, within `length`, the line first goes under the
    /// heightfield (0 if `start` is in it already).
    fn under(&self, start: Vec3, dir: Vec3, length: f32) -> Option<f32>;
    /// Whether the ground is still there at `p` (dug out, it hides nothing).
    fn solid_at(&self, _p: Vec3) -> bool {
        true
    }
    /// Whether ground shaped over the heightfield (stamped, built, filled) stands across the line
    /// further than `margin` from either end.
    fn shaped_across(&self, _from: Vec3, _to: Vec3, _margin: f32) -> bool {
        false
    }
}

/// What stands across a line but is no hull (a trunk's core, a boulder's).
pub trait Cover: Send + Sync {
    /// Whether it stands across the line from `from` to `to`, further than `margin` from either
    /// end.
    fn across(&self, from: Vec3, to: Vec3, margin: f32) -> bool;
}

/// What hides only in depth (smoke).
pub trait Veil: Send + Sync {
    /// Whether at least `depth` of it lies on the line from `from` to `to`, further than
    /// `margin` from either end.
    fn hides(&self, from: Vec3, to: Vec3, margin: f32, depth: f32) -> bool;
}

/// Everything that stands in the way of sight in a world, gathered once (see the module docs).
pub struct Sightlines {
    rules: Rules,
    solids: Vec<Arc<dyn Solid>>,
    relief: Option<Arc<dyn Relief>>,
    covers: Vec<Arc<dyn Cover>>,
    veils: Vec<Arc<dyn Veil>>,
    /// Lines already asked, by their ends' bits, when it remembers.
    memo: Option<Mutex<HashMap<[u32; 6], bool>>>,
}

impl Sightlines {
    /// Nothing in the way yet, lines judged by `rules`.
    pub fn new(rules: Rules) -> Sightlines {
        Sightlines { rules, solids: Vec::new(), relief: None, covers: Vec::new(), veils: Vec::new(), memo: None }
    }

    /// Nothing in the way of anything.
    pub fn none() -> Sightlines {
        Sightlines::new(Rules { margin: 0.0, touching: 0.0, probe: 0.0, depth: 0.0 })
    }

    /// With `solid` in the way too.
    pub fn with_solid(mut self, solid: Arc<dyn Solid>) -> Sightlines {
        self.solids.push(solid);
        self
    }

    /// With `relief` the ground.
    pub fn with_relief(mut self, relief: Arc<dyn Relief>) -> Sightlines {
        self.relief = Some(relief);
        self
    }

    /// With `cover` in the way too.
    pub fn with_cover(mut self, cover: Arc<dyn Cover>) -> Sightlines {
        self.covers.push(cover);
        self
    }

    /// With `veil` in the way too.
    pub fn with_veil(mut self, veil: Arc<dyn Veil>) -> Sightlines {
        self.veils.push(veil);
        self
    }

    /// Keeping every line it is asked about ([`Sightlines::clear`]): for what asks the same lines
    /// again within its life (a tick).
    pub fn remembering(mut self) -> Sightlines {
        self.memo = Some(Mutex::new(HashMap::new()));
        self
    }

    pub fn rules(&self) -> &Rules {
        &self.rules
    }

    /// The line from `from` to `to` as solids are tested against it.
    pub fn line(&self, from: Vec3, to: Vec3) -> Segment {
        Segment::new(from, to, self.rules.margin, 0.0)
    }

    /// Whether the line from `from` to `to` is clear: nothing solid and no veil between.
    pub fn clear(&self, from: Vec3, to: Vec3) -> bool {
        let Some(memo) = &self.memo else { return self.open(from, to) && !self.veiled(from, to) };
        let key = [from.x, from.y, from.z, to.x, to.y, to.z].map(f32::to_bits);
        if let Some(&kept) = memo.lock().expect("no panic holds it").get(&key) {
            return kept;
        }
        let clear = self.open(from, to) && !self.veiled(from, to);
        memo.lock().expect("no panic holds it").insert(key, clear);
        clear
    }

    /// Whether nothing solid stands between `from` and `to`: no solid, no ground and no cover.
    pub fn open(&self, from: Vec3, to: Vec3) -> bool {
        let line = self.line(from, to);
        let t = self.rules.touching;
        self.solids.iter().all(|s| s.clear(&line))
            && !self.under_ground(from, to)
            && !self.covers.iter().any(|c| c.across(from, to, t))
    }

    /// Whether a veil hides `to` from `from`.
    pub fn veiled(&self, from: Vec3, to: Vec3) -> bool {
        let (t, depth) = (self.rules.touching, self.rules.depth);
        self.veils.iter().any(|v| v.hides(from, to, t, depth))
    }

    /// Whether the line goes through the ground (see the module docs).
    fn under_ground(&self, from: Vec3, to: Vec3) -> bool {
        let Some(relief) = &self.relief else { return false };
        let t = self.rules.touching;
        let delta = to - from;
        let length = delta.length();
        if length <= 2.0 * t {
            return false;
        }
        let dir = delta * (1.0 / length);
        let start = from + dir * t;
        // Asked a little past where it goes under, and further in: a line entering a steep
        // hillside at a grazing angle runs a few centimetres under the heightfield's surface
        // there, where matter (in voxels) may not reach up to it.
        let hill = relief
            .under(start, dir, length - 2.0 * t)
            .is_some_and(|at| PROBES.iter().any(|&k| relief.solid_at(start + dir * (at + self.rules.probe * k))));
        hill || relief.shaped_across(from, to, t)
    }

    /// Whether eyes at `eye` see anything of `target`: within `range` of its centre, and a clear
    /// line to one of its [`sight_points`].
    pub fn sees(&self, eye: Vec3, target: &Aabb, range: f32) -> bool {
        if (target.center() - eye).length() > range {
            return false;
        }
        sight_points(target).into_iter().any(|to| self.clear(eye, to))
    }

    /// Whether any of `eyes` sees `target` within `range` (the first that does, in order).
    pub fn sees_any(&self, eyes: &[Vec3], target: &Aabb, range: f32) -> bool {
        eyes.iter().any(|&eye| self.sees(eye, target, range))
    }

    /// Whether eyes at `eye` see `target` now, or would if they went on at `eye_motion` and it at
    /// `motion` (each how far it moves in the moment looked ahead): from where each would be
    /// then.
    pub fn sees_ahead(&self, eye: Vec3, eye_motion: Vec3, target: &Aabb, motion: Vec3, range: f32) -> bool {
        self.sees(eye, target, range)
            || ((eye_motion != Vec3::ZERO || motion != Vec3::ZERO)
                && self.sees(eye + eye_motion, &Aabb { min: target.min + motion, max: target.max + motion }, range))
    }
}

/// Where on a box eyes look for it: its centre, its top and its bottom (0.8 of its half height
/// out), so a head over a low wall is seen.
pub fn sight_points(target: &Aabb) -> [Vec3; 3] {
    let center = target.center();
    let dy = Vec3::new(0.0, target.half_extents().y * 0.8, 0.0);
    [center, center + dy, center - dy]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Hull;

    const RULES: Rules = Rules { margin: 1e-3, touching: 1.0, probe: 0.05, depth: 2.5 };

    /// A hill: ground at height 5 between x = 4 and x = 6, flat 0 elsewhere.
    struct Hill;
    impl Relief for Hill {
        fn under(&self, start: Vec3, dir: Vec3, length: f32) -> Option<f32> {
            let mut t = 0.0;
            while t <= length {
                let p = start + dir * t;
                let h = if p.x >= 4.0 && p.x <= 6.0 { 5.0 } else { 0.0 };
                if p.y < h {
                    return Some(t);
                }
                t += 0.1;
            }
            None
        }
    }

    struct Smoke;
    impl Veil for Smoke {
        fn hides(&self, from: Vec3, to: Vec3, margin: f32, depth: f32) -> bool {
            // A cloud 3 m deep between z = 10 and 13.
            let (a, b) = (from.z.min(to.z) + margin, from.z.max(to.z) - margin);
            (b.min(13.0) - a.max(10.0)) >= depth
        }
    }

    #[test]
    fn walls_hills_and_smoke_stop_a_line_and_nothing_else_does() {
        let wall = Hull::boxed(Aabb { min: Vec3::new(-1.0, 0.0, 4.0), max: Vec3::new(1.0, 3.0, 4.3) });
        let lines = Sightlines::new(RULES)
            .with_solid(Arc::new(HullIndex::new(vec![wall])))
            .with_relief(Arc::new(Hill))
            .with_veil(Arc::new(Smoke))
            .remembering();
        let eye = Vec3::new(0.0, 1.0, 0.0);
        assert!(!lines.clear(eye, Vec3::new(0.0, 1.0, 8.0)), "the wall");
        assert!(!lines.clear(Vec3::new(0.0, 1.0, 0.0), Vec3::new(10.0, 1.0, 0.0)), "the hill");
        assert!(lines.clear(Vec3::new(0.0, 6.0, 0.0), Vec3::new(10.0, 6.0, 0.0)), "over the hill");
        assert!(lines.veiled(Vec3::new(20.0, 1.0, 8.0), Vec3::new(20.0, 1.0, 16.0)), "the smoke");
        assert!(!lines.veiled(Vec3::new(20.0, 1.0, 11.0), Vec3::new(20.0, 1.0, 12.5)), "too little of it");
        // Asked again: the same answer, remembered.
        assert!(!lines.clear(eye, Vec3::new(0.0, 1.0, 8.0)));
        let target = Aabb::from_center(Vec3::new(0.0, 0.9, 8.0), Vec3::new(0.4, 0.9, 0.4));
        assert!(!lines.sees(eye, &target, 30.0));
        // Its head over a lower wall is seen.
        let low = Hull::boxed(Aabb { min: Vec3::new(-1.0, 0.0, 4.0), max: Vec3::new(1.0, 1.2, 4.3) });
        let over = Sightlines::new(RULES).with_solid(Arc::new(HullIndex::new(vec![low])));
        assert!(over.sees(Vec3::new(0.0, 1.6, 0.0), &target, 30.0));
        assert!(!over.sees(Vec3::new(0.0, 1.6, 0.0), &target, 5.0), "out of range");
        // Rounding the corner in a moment: seen ahead.
        let hidden = Aabb::from_center(Vec3::new(0.0, 0.9, 8.0), Vec3::new(0.4, 0.9, 0.4));
        assert!(lines.sees_ahead(eye, Vec3::ZERO, &hidden, Vec3::new(3.0, 0.0, 0.0), 30.0));
        assert!(Sightlines::none().clear(eye, Vec3::new(0.0, 1.0, 8.0)));
    }
}
