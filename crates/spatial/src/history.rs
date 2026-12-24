//! Where a body was: a fixed ring of its last ticks' boxes ([`History`]), plain data a host keeps
//! in its world, so a strike can meet a body where whoever struck saw it (lag compensation), and
//! replays and predictions meet it alike.
//!
//! **Six bytes a tick.** A body keeps one shape, so a box is kept as its centre around the one
//! `half`; a centre is kept to the millimetre, as how far it is from the ring's `anchor` (whole
//! millimetres too) on each axis, an `i16` each. A body that strays further than an `i16` reaches
//! (32.7 m) from the anchor moves the anchor to where it is, and every centre kept is measured
//! from there instead, exactly; one that cannot be (a teleport further than that within the ring)
//! ends the ring before it. Every side rounds alike, so a prediction and its server strike the
//! same boxes. Between two ticks a box is interpolated, unless the body moved further than
//! `teleport` between them (it snapped: no box is invented along the way).

use bytemuck::{Pod, Zeroable};
use integra_kernel::math::{Aabb, Vec3};
use serde::{Deserialize, Serialize};

/// A ring of a body's last ticks' boxes (see the module docs): entry `t % CAPACITY` for tick `t`.
#[derive(Clone, Copy, PartialEq, Debug, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct History {
    /// The tick of the newest entry.
    pub newest: u64,
    /// How many entries back from `newest` are kept (1..=its depth).
    pub len: u32,
    /// The half extents of every box kept.
    pub half: Vec3,
    /// What every centre is measured from, in whole millimetres of the world's axes.
    pub anchor: [i32; 3],
    /// The centre of each tick's box, in millimetres from `anchor`.
    pub centre: [[i16; 3]; History::CAPACITY],
    /// Nothing: the room `newest` rounds the rest up to, made explicit.
    pub unused: u32,
}

impl Default for History {
    fn default() -> Self {
        History::zeroed()
    }
}

/// A history keeps its centres to the millimetre: this many to a metre.
const MM: f32 = 1000.0;

/// `v` metres in whole millimetres, rounded to the nearest (one IEEE multiplication and a
/// rounding: the same on every target).
pub fn millimetres(v: f32) -> i32 {
    (v * MM).round() as i32
}

impl History {
    /// The most ticks it has room for.
    pub const CAPACITY: usize = 32;

    /// The centre kept for tick `tick` (one of the kept ticks).
    pub fn centre(&self, tick: u64) -> Vec3 {
        let q = self.centre[(tick % Self::CAPACITY as u64) as usize];
        let axis = |i: usize| (self.anchor[i] + q[i] as i32) as f32 / MM;
        Vec3::new(axis(0), axis(1), axis(2))
    }

    fn entry(&self, tick: u64) -> Aabb {
        Aabb::from_center(self.centre(tick), self.half)
    }

    /// The oldest tick kept.
    pub fn oldest(&self) -> u64 {
        self.newest + 1 - self.len.max(1) as u64
    }

    /// The box as of tick `at` (fractional: between two ticks' boxes, unless it moved more than
    /// `teleport` between them), clamped to the oldest kept; `None` from the newest on (the
    /// present is the body's own box) or with nothing kept.
    pub fn at(&self, at: f64, teleport: f32) -> Option<Aabb> {
        if self.len == 0 || at >= self.newest as f64 {
            return None;
        }
        let at = at.max(self.oldest() as f64);
        let from = at.floor() as u64;
        let t = (at - from as f64) as f32;
        let (a, b) = (self.entry(from), self.entry((from + 1).min(self.newest)));
        if t > 0.0 && (b.center() - a.center()).length_squared() > teleport * teleport {
            return Some(if integra_kernel::fault!("spatial.history_teleport_gives_old_box") { a } else { b });
        }
        Some(Aabb { min: a.min.lerp(b.min, t), max: a.max.lerp(b.max, t) })
    }

    /// Keep a body at `pos` with half extents `half` as tick `tick`'s, after the last one kept
    /// (any gap, time sent back, or another shape starts it over), `depth` ticks at most.
    pub fn keep(&mut self, tick: u64, pos: Vec3, half: Vec3, depth: u32) {
        let depth = depth.clamp(1, Self::CAPACITY as u32);
        let continues = self.len > 0 && tick == self.newest + 1 && half == self.half;
        self.len = if continues { (self.len + 1).min(depth) } else { 1 };
        self.newest = tick;
        self.half = half;
        let at = [millimetres(pos.x), millimetres(pos.y), millimetres(pos.z)];
        if self.len == 1 {
            self.anchor = at;
        } else if (0..3).any(|i| i16::try_from(i64::from(at[i]) - i64::from(self.anchor[i])).is_err()) {
            self.rebase(at);
        }
        self.centre[(tick % Self::CAPACITY as u64) as usize] = [0, 1, 2].map(|i| (at[i] - self.anchor[i]) as i16);
    }

    /// Measure every centre kept before the newest from `anchor` instead, newest first: exactly,
    /// as far back as each still fits an `i16` from there; the ring ends after the last that does.
    fn rebase(&mut self, anchor: [i32; 3]) {
        let shift = [0, 1, 2].map(|i| i64::from(anchor[i]) - i64::from(self.anchor[i]));
        let mut kept = 1;
        while kept < self.len {
            let slot = &mut self.centre[((self.newest - kept as u64) % Self::CAPACITY as u64) as usize];
            let moved = [0, 1, 2].map(|i| i16::try_from(i64::from(slot[i]) - shift[i]));
            let [Ok(x), Ok(y), Ok(z)] = moved else { break };
            *slot = [x, y, z];
            kept += 1;
        }
        self.len = kept;
        self.anchor = anchor;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TELEPORT: f32 = 4.0;

    fn to_the_mm(v: Vec3) -> Vec3 {
        Vec3::new(millimetres(v.x) as f32 / MM, millimetres(v.y) as f32 / MM, millimetres(v.z) as f32 / MM)
    }

    #[test]
    fn it_gives_back_each_ticks_box_and_starts_over_on_a_new_shape() {
        let depth = History::CAPACITY as u32;
        let half = Vec3::new(0.3, 0.9, 0.3);
        let at = |t: u64| Vec3::new(t as f32 * 0.137, 1.0 + t as f32 * 0.01, -(t as f32) * 0.291);
        let mut h = History::default();
        for t in 1..=depth as u64 + 4 {
            h.keep(t, at(t), half, depth);
        }
        assert_eq!(h.len, depth);
        for t in h.oldest()..h.newest {
            assert_eq!(h.at(t as f64, TELEPORT), Some(Aabb::from_center(to_the_mm(at(t)), half)), "tick {t}");
        }
        assert_eq!(h.at(h.newest as f64, TELEPORT), None, "the present is the body's own box");
        let next = h.newest + 1;
        h.keep(next, at(next), half * 2.0, depth);
        assert_eq!(h.len, 1, "another shape starts it over");
    }

    #[test]
    fn a_body_that_strays_from_its_anchor_keeps_every_centre_and_a_far_teleport_ends_it() {
        let (depth, half) = (16, Vec3::new(0.3, 0.9, 0.3));
        let at = |t: u64| Vec3::new(5000.0 + t as f32 * 0.5, 2.0, -1234.5678);
        let mut h = History::default();
        for t in 1..=400u64 {
            h.keep(t, at(t), half, depth);
            assert_eq!(h.len, depth.min(t as u32));
            for back in 0..h.len as u64 {
                assert_eq!(h.centre(t - back), to_the_mm(at(t - back)));
            }
        }
        h.keep(401, at(400) + Vec3::new(0.0, 0.0, 40.0), half, depth);
        assert_eq!(h.len, 1);
        h.keep(402, at(400) + Vec3::new(0.0, 0.0, 20.0), half, depth);
        assert_eq!(h.len, 2);
    }

    #[test]
    fn a_body_from_one_end_of_the_axes_to_the_other_starts_a_new_ring() {
        let half = Vec3::new(0.3, 0.9, 0.3);
        let mut h = History::default();
        for t in 1..8u64 {
            // Further than whole millimetres reach, so both are held to the ends of an i32.
            let x = if t % 2 == 0 { -3e6 } else { 3e6 };
            h.keep(t, Vec3::new(x, 0.0, 0.0), half, 8);
            assert_eq!((h.len, h.anchor[0]), (1, millimetres(x)));
            assert_eq!(h.centre(t).x, millimetres(x) as f32 / MM);
        }
    }

    #[test]
    fn between_ticks_it_interpolates_unless_the_body_snapped() {
        let half = Vec3::new(0.3, 0.9, 0.3);
        let mut h = History::default();
        h.keep(1, Vec3::ZERO, half, 8);
        h.keep(2, Vec3::new(1.0, 0.0, 0.0), half, 8);
        h.keep(3, Vec3::new(9.0, 0.0, 0.0), half, 8);
        h.keep(4, Vec3::new(9.0, 0.0, 0.0), half, 8);
        assert!((h.at(1.5, TELEPORT).unwrap().center().x - 0.5).abs() < 1e-6);
        assert_eq!(h.at(2.5, TELEPORT).unwrap().center().x, 9.0, "a snap is no path");
    }
}
