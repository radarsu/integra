//! A damped spring around 0 ([`Spring`]): what carries a value out and back (a camera's kick) or
//! eases one towards a goal of its own (a camera settling where it should be).
//!
//! It is advanced by its exact (closed-form) solution, so it is stable and accurate for any frame
//! time: one long frame lands where many short ones would. A damping ratio below 1 overshoots a
//! little on the way back, which reads as weight; 1 returns without overshoot, as fast as that
//! can; above 1 is sluggish.
//!
//! It moves the same to the bit on every target ([`elementary`](crate::elementary)), so rules may
//! place a camera with it.

use crate::elementary::{atan2, exp, ln, sin_cos};

/// Below these the spring is put exactly at rest, so it never lingers in denormals.
const REST_VALUE: f32 = 1e-6;
const REST_VELOCITY: f32 = 1e-5;

/// A damped spring around 0: `x'' = -ω²·x - 2ζω·x'`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    /// Angular frequency, radians per second.
    omega: f32,
    /// Damping ratio.
    zeta: f32,
    value: f32,
    velocity: f32,
}

impl Spring {
    /// At rest, with an undamped natural `frequency` in Hz and a `damping` ratio (below 1
    /// overshoots, 1 is critically damped, above 1 is sluggish).
    pub fn new(frequency: f32, damping: f32) -> Self {
        Spring { omega: std::f32::consts::TAU * frequency.max(0.0), zeta: damping.max(0.0), value: 0.0, velocity: 0.0 }
    }

    /// The same spring `value` from rest and moving at `velocity` units per second: one that
    /// follows a goal of its own (a camera easing towards where it should be) is the distance to
    /// that goal, set up again as the goal moves.
    pub fn moving(self, value: f32, velocity: f32) -> Self {
        Spring { value, velocity, ..self }
    }

    /// The displacement from rest, in whatever unit the spring is used for.
    pub fn value(&self) -> f32 {
        self.value
    }

    /// The velocity, units per second.
    pub fn velocity(&self) -> f32 {
        self.velocity
    }

    pub fn at_rest(&self) -> bool {
        self.value == 0.0 && self.velocity == 0.0
    }

    /// Adds `v` units per second to the velocity.
    pub fn impulse(&mut self, v: f32) {
        self.velocity += v;
    }

    /// How far the spring swings at its peak, per unit of velocity impulse given at rest
    /// (seconds). Dividing a wanted peak by it gives the impulse that reaches that peak.
    pub fn peak_gain(&self) -> f32 {
        let (w, z) = (self.omega, self.zeta);
        if w <= 0.0 {
            return 0.0;
        }
        if (z - 1.0).abs() < 1e-3 {
            // x = v·t·e^(-ωt), largest at t = 1/ω.
            return 1.0 / (w * std::f32::consts::E);
        }
        if z < 1.0 {
            // x = v/ωd·e^(-ζωt)·sin(ωd·t), largest where tan(ωd·t) = ωd/(ζω).
            let wd = w * (1.0 - z * z).sqrt();
            let t = atan2(wd, z * w) / wd;
            return exp(-z * w * t) / w;
        }
        // x = v/(r1 - r2)·(e^(r1·t) - e^(r2·t)), largest where r1·e^(r1·t) = r2·e^(r2·t).
        let root = (z * z - 1.0).sqrt();
        let (r1, r2) = (-w * (z - root), -w * (z + root));
        let t = ln(r2 / r1) / (r1 - r2);
        (exp(r1 * t) - exp(r2 * t)) / (r1 - r2)
    }

    /// Advances the spring `dt` seconds along its exact solution.
    pub fn update(&mut self, dt: f32) {
        if self.at_rest() || dt <= 0.0 {
            return;
        }
        let (w, z, x0, v0) = (self.omega, self.zeta, self.value, self.velocity);
        let (x, v) = if w <= 0.0 {
            (x0 + v0 * dt, v0)
        } else if (z - 1.0).abs() < 1e-3 {
            let e = exp(-w * dt);
            let b = v0 + w * x0;
            (e * (x0 + b * dt), e * (v0 - w * b * dt))
        } else if z < 1.0 {
            let a = z * w;
            let wd = w * (1.0 - z * z).sqrt();
            let e = exp(-a * dt);
            let (s, c) = sin_cos(wd * dt);
            (e * (x0 * c + (v0 + a * x0) / wd * s), e * (v0 * c - (a * v0 + w * w * x0) / wd * s))
        } else {
            let root = (z * z - 1.0).sqrt();
            let (r1, r2) = (-w * (z - root), -w * (z + root));
            let c2 = (v0 - r1 * x0) / (r2 - r1);
            let c1 = x0 - c2;
            let (e1, e2) = (exp(r1 * dt), exp(r2 * dt));
            (c1 * e1 + c2 * e2, r1 * c1 * e1 + r2 * c2 * e2)
        };
        if x.abs() < REST_VALUE && v.abs() < REST_VELOCITY {
            (self.value, self.velocity) = (0.0, 0.0);
        } else {
            (self.value, self.velocity) = (x, v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f32 = 1e-5;

    #[test]
    fn spring_overshoots_and_returns_to_rest() {
        let mut s = Spring::new(4.0, 0.5);
        s.impulse(1.0);
        let mut peak = 0f32;
        let mut lowest = 0f32;
        for _ in 0..600 {
            s.update(1.0 / 120.0);
            peak = peak.max(s.value());
            lowest = lowest.min(s.value());
        }
        assert!(peak > 0.0);
        assert!(lowest < 0.0 && lowest > -peak, "under-damped: a small overshoot past rest ({lowest} vs {peak})");
        assert!((peak - s.peak_gain()).abs() < peak * 0.01, "peak_gain predicts the peak: {peak} {}", s.peak_gain());
        assert!(s.at_rest(), "settles: {} {}", s.value(), s.velocity());

        // Critically damped and over-damped do not overshoot; peak_gain still predicts the peak.
        for zeta in [1.0, 2.0] {
            let mut s = Spring::new(4.0, zeta);
            s.impulse(1.0);
            let (mut peak, mut lowest) = (0f32, 0f32);
            for _ in 0..1200 {
                s.update(1.0 / 240.0);
                peak = peak.max(s.value());
                lowest = lowest.min(s.value());
            }
            assert!(lowest >= -EPS, "zeta {zeta}: {lowest}");
            assert!((peak - s.peak_gain()).abs() < peak * 0.01, "zeta {zeta}: {peak} {}", s.peak_gain());
        }
    }

    #[test]
    fn spring_is_stable_and_exact_at_long_frames() {
        let (mut coarse, mut fine) = (Spring::new(8.0, 0.4), Spring::new(8.0, 0.4));
        coarse.impulse(3.0);
        fine.impulse(3.0);
        for _ in 0..8 {
            coarse.update(0.25);
            for _ in 0..250 {
                fine.update(0.001);
            }
            assert!(coarse.value().abs() <= 3.0 * coarse.peak_gain() + EPS, "bounded: {}", coarse.value());
            assert!((coarse.value() - fine.value()).abs() < 1e-3, "{} vs {}", coarse.value(), fine.value());
        }
        assert!(coarse.value().abs() < 1e-3);
    }

    #[test]
    fn a_moving_spring_carries_on_from_where_it_is() {
        // Critically damped towards its goal from 1 unit off: it closes in without passing it.
        let mut s = Spring::new(2.0, 1.0).moving(1.0, 0.0);
        let mut last = s.value();
        for _ in 0..240 {
            s.update(1.0 / 60.0);
            assert!(s.value() >= 0.0 && s.value() <= last, "{} after {last}", s.value());
            last = s.value();
        }
        assert!(s.value() < 1e-3);
        assert_eq!(Spring::new(2.0, 1.0).moving(0.0, 0.0), Spring::new(2.0, 1.0));
    }

    /// The camera's place is what a player aims from, so a server and a browser must find the same one:
    /// the bits here are every target's.
    #[test]
    fn a_spring_has_the_same_bits_on_every_target() {
        let mut bits = crate::hash::Fnv64::new();
        for i in 0..400 {
            let mut s = Spring::new(0.5 + 0.01 * i as f32, 0.1 + 0.005 * i as f32).moving(1.0, i as f32 - 200.0);
            bits.write_u64(s.peak_gain().to_bits() as u64);
            for frame in 1..=60 {
                s.update(0.001 * frame as f32);
                bits.write_u64((s.value().to_bits() as u64) << 32 | s.velocity().to_bits() as u64);
            }
        }
        assert_eq!(bits.finish(), 0x04b9_ab6b_8cb8_431c, "{:#018x}", bits.finish());
    }
}
