//! **Motion**: how what an effect flings moves, one way for every effect, as a function of how it
//! was flung and the time since (so a frame draws it wherever it is, and nothing is kept).
//!
//! - **An arc** ([`Arc`]): thrown and falling under a gravity (the world's, or a share of it for
//!   what the air holds up), nothing slowing it. What the ground does to it is the caller's
//!   choice, said by the call: [`Arc::before`] ends it where it comes down through the floor (a
//!   drop, a grain, an ember: gone as it lands), [`Arc::bouncing`] bounces it once off the floor
//!   and slides it to rest (a piece of debris, a clod).
//! - **Slowed by the air** ([`dragged`]): a spark shot off fast, losing its speed as it goes and
//!   sagging as it falls.
//! - **A drop of liquid** ([`drop`]) is streaked along its flight, however it was thrown.
//! - **A glint** ([`glint`]) where light catches steel: four fine rays crossing square to the
//!   line of sight, upright on the picture ([`across`]: two directions square to a line, the
//!   first level wherever the line is not upright).

use integra_math::vec::{add, cross, normalize_or_zero, scale, sub};

use crate::{Particle, Sprite};

/// How long a drop's streak is for each m/s it flies (s).
pub const DROP_STREAK: f32 = 0.028;

/// Something thrown from `from` at `velocity`, falling under `gravity` (m/s², downwards along
/// −y), nothing slowing it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arc {
    pub from: [f32; 3],
    pub velocity: [f32; 3],
    pub gravity: f32,
}

impl Arc {
    /// Where it is `t` seconds after it was thrown.
    pub fn at(&self, t: f32) -> [f32; 3] {
        let [x, y, z] = add(self.from, scale(self.velocity, t));
        [x, y - 0.5 * self.gravity * t * t, z]
    }

    /// How fast it goes then.
    pub fn velocity_at(&self, t: f32) -> [f32; 3] {
        let [x, y, z] = self.velocity;
        [x, y - self.gravity * t, z]
    }

    /// Seconds after it was thrown it comes down through the height `floor`; never (infinite)
    /// if it does not (thrown from under it and never reaching it, or nothing pulling it down).
    pub fn down(&self, floor: f32) -> f32 {
        let (vy, over) = (self.velocity[1], self.from[1] - floor);
        let disc = vy * vy + 2.0 * self.gravity * over;
        if self.gravity <= 0.0 || disc < 0.0 { f32::INFINITY } else { (vy + disc.sqrt()) / self.gravity }
    }

    /// Where it is and how fast it goes `t` seconds on, until it has come down through `floor`:
    /// it ends there (none after).
    pub fn before(&self, floor: f32, t: f32) -> Option<([f32; 3], [f32; 3])> {
        let at = self.at(t);
        (at[1] >= floor).then(|| (at, self.velocity_at(t)))
    }

    /// Where it is `t` seconds on, bouncing once off the ground at `floor` and sliding to rest;
    /// and how long it has been tumbling (it stops turning once it settles).
    pub fn bouncing(&self, floor: f32, t: f32) -> ([f32; 3], f32) {
        let t1 = self.down(floor);
        if t <= t1 || !t1.is_finite() {
            return (self.at(t), t);
        }
        let p1 = self.at(t1);
        let vy = self.velocity_at(t1)[1];
        let v1 = [self.velocity[0] * 0.45, -vy * 0.3, self.velocity[2] * 0.45];
        let t2 = t1 + 2.0 * v1[1] / self.gravity;
        if t <= t2 {
            let bounce = Arc { from: [p1[0], floor, p1[2]], velocity: v1, gravity: self.gravity };
            return (bounce.at(t - t1), t);
        }
        // Sliding to rest.
        let slide = (t - t2).min(0.25);
        let p2 = [p1[0] + v1[0] * (t2 - t1), floor, p1[2] + v1[2] * (t2 - t1)];
        let rest = add(p2, scale([v1[0], 0.0, v1[2]], (slide - slide * slide * 2.0).max(0.0)));
        (rest, t2 + slide * 0.5)
    }
}

/// Something shot off at `velocity`, its speed lost to the air at `drag` (1/s: the share it loses
/// in a moment) as it sags under `fall` (m/s²), `t` seconds on: how far it has come from where it
/// started, and how fast it goes then.
pub fn dragged(velocity: [f32; 3], drag: f32, fall: f32, t: f32) -> ([f32; 3], [f32; 3]) {
    let kept = (-drag * t).exp();
    let gone = if drag > 0.0 { (1.0 - kept) / drag } else { t };
    let [x, y, z] = scale(velocity, gone);
    let [vx, vy, vz] = scale(velocity, kept);
    ([x, y - 0.5 * fall * t * t, z], [vx, vy - fall * t, vz])
}

/// A drop of liquid at `at` flying at `velocity`, `radius` across, `colour` (linear RGB) and
/// `opacity`: streaked along its flight ([`DROP_STREAK`]).
pub fn drop(at: [f32; 3], velocity: [f32; 3], radius: f32, colour: [f32; 3], opacity: f32) -> Particle {
    Particle::new(at, radius, colour, opacity, Sprite::Drop).with_stretch(scale(velocity, DROP_STREAK))
}

/// Two unit directions square to `n` (unit) and to each other, the first level (square to +y)
/// wherever `n` is not near upright: a cross drawn with them stands upright on the picture, and
/// a spray flung round `n` has a side and an under.
pub fn across(n: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let side = if n[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let u = normalize_or_zero(cross(n, side));
    (u, normalize_or_zero(cross(n, u)))
}

/// A glint at `at`: four fine rays (`ray` metres thick) `size` long crossing there square to the
/// line from `eye`, brightest at the heart, and a soft point of light.
pub fn glint(at: [f32; 3], eye: [f32; 3], size: f32, ray: f32, colour: [f32; 3], out: &mut Vec<Particle>) {
    let (u, w) = across(normalize_or_zero(sub(at, eye)));
    for way in [u, scale(u, -1.0), w, scale(w, -1.0)] {
        out.push(
            Particle::new(add(at, scale(way, size * 0.25)), ray, colour, 0.0, Sprite::Spark)
                .with_stretch(scale(way, -size * 0.5)),
        );
    }
    out.push(Particle::new(at, size * 0.3, colour.map(|c| c * 0.5), 0.0, Sprite::Glow).with_param(0.3));
}

#[cfg(test)]
mod tests {
    use super::*;
    use integra_math::vec::{dot, length};

    #[test]
    fn an_arc_ends_where_it_comes_down_and_a_bounce_rests_on_the_floor() {
        let arc = Arc { from: [0.0, 1.0, 0.0], velocity: [2.0, 4.0, 0.0], gravity: 20.0 };
        let down = arc.down(0.0);
        assert!(arc.at(down)[1].abs() < 1e-4, "it comes down on the floor");
        assert!(arc.before(0.0, down * 0.99).is_some() && arc.before(0.0, down * 1.01).is_none());
        let (rest, _) = arc.bouncing(0.0, 5.0);
        assert!(rest[1].abs() < 1e-4, "it lies on the floor: {rest:?}");
        let never = Arc { from: [0.0, -2.0, 0.0], velocity: [0.0; 3], gravity: 20.0 };
        assert!(never.down(0.0).is_infinite(), "thrown under the floor, it never comes down through it");
    }

    #[test]
    fn dragged_slows_to_a_stop_and_sags_as_it_falls() {
        let (gone, v) = dragged([10.0, 0.0, 0.0], 5.0, 0.0, 10.0);
        assert!((gone[0] - 2.0).abs() < 1e-3 && length(v) < 1e-3, "it goes speed/drag and stops: {gone:?}");
        let (sag, v) = dragged([0.0; 3], 5.0, 8.0, 0.5);
        assert!((sag[1] + 1.0).abs() < 1e-4 && (v[1] + 4.0).abs() < 1e-4, "it falls as it sags: {sag:?} {v:?}");
    }

    #[test]
    fn across_is_square_to_its_line_and_to_itself_and_level_where_it_can_be() {
        for n in
            [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], normalize_or_zero([0.3, 0.95, 0.1]), normalize_or_zero([0.6, 0.3, -0.7])]
        {
            let (u, w) = across(n);
            assert!(dot(u, n).abs() < 1e-5 && dot(w, n).abs() < 1e-5 && dot(u, w).abs() < 1e-5);
            assert!((length(u) - 1.0).abs() < 1e-5 && (length(w) - 1.0).abs() < 1e-5);
            if n[1].abs() < 0.9 {
                assert!(u[1].abs() < 1e-6, "level across a line that is not upright: {u:?}");
            }
        }
    }

    #[test]
    fn a_glint_crosses_square_to_the_line_of_sight() {
        let mut out = Vec::new();
        glint([0.0, 1.0, -5.0], [0.0, 1.0, 0.0], 0.4, 0.01, [1.0; 3], &mut out);
        assert_eq!(out.len(), 5);
        for ray in &out[..4] {
            assert!(ray.stretch[2].abs() < 1e-6, "a ray lies square to the line of sight: {:?}", ray.stretch);
        }
    }
}
