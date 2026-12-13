//! A storm's deck of cloud ([`Storm`]) as the sky's shaders read it (storm.wgsl): the lanes of
//! the scene uniform after the atmosphere's (`air::uniform`), on every tier.
//!
//! ```text
//! lane 0   centre x, centre z, base (world Y), thickness
//! lane 1   reach, hole, edge, relief                        (reach ≤ hole: nothing drawn)
//! lane 2   albedo rgb, 1 / size
//! lane 3   under rgb, spin (radians a second)
//! lane 4   rain, above rgb
//! lane 5   heart (radius), sink, heart_dark
//! 6..9     a glow each: x, z, radius, intensity
//! ```

use crate::lighting::{STORM_GLOWS, Storm};

/// How many of the scene uniform's lanes the deck takes.
pub(crate) const VEC4S: usize = 6 + STORM_GLOWS;

/// `storm`'s lanes (all zero where there is none to draw, which the shaders test first).
pub(crate) fn uniform(storm: &Storm) -> [[f32; 4]; VEC4S] {
    let mut u = [[0.0; 4]; VEC4S];
    if !storm.drawn() {
        return u;
    }
    let s = storm;
    u[0] = [s.centre[0], s.centre[1], s.base, s.thickness.max(1.0)];
    u[1] = [s.reach, s.hole.max(0.0), s.edge.clamp(1.0, s.reach.max(1.0)), s.relief.max(0.0)];
    u[2] = [s.albedo[0], s.albedo[1], s.albedo[2], 1.0 / s.size.max(1.0)];
    u[3] = [s.under[0].max(0.0), s.under[1].max(0.0), s.under[2].max(0.0), s.spin];
    u[4] = [s.rain.clamp(0.0, 1.0), s.above[0].max(0.0), s.above[1].max(0.0), s.above[2].max(0.0)];
    u[5] = [s.heart.max(0.0), s.sink.max(0.0), s.heart_dark.clamp(0.0, 1.0), 0.0];
    for (lane, g) in u[6..].iter_mut().zip(&s.glows) {
        *lane = [g.at[0], g.at[1], g.radius.max(1.0), g.intensity.max(0.0)];
    }
    u
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::Glow;

    #[test]
    fn a_storm_with_nothing_to_draw_leaves_its_lanes_empty() {
        assert_eq!(uniform(&Storm::NONE), [[0.0; 4]; VEC4S]);
        let torn = Storm { reach: 300.0, hole: 300.0, ..Storm::NONE };
        assert_eq!(uniform(&torn), [[0.0; 4]; VEC4S], "torn open all the way");
        let mut storm = Storm { reach: 300.0, base: 70.0, thickness: 120.0, edge: 60.0, size: 80.0, ..Storm::NONE };
        storm.glows[2] = Glow { at: [5.0, -3.0], radius: 90.0, intensity: 2.0 };
        let u = uniform(&storm);
        assert_eq!(u[1][0], 300.0);
        assert!((u[2][3] - 1.0 / 80.0).abs() < 1e-6);
        assert_eq!(u[8], [5.0, -3.0, 90.0, 2.0]);
    }
}
