//! How far the wind has carried the air: what drifts on it (clouds, rain and snow, the gusts over a
//! field, a puddle's ripples) is where its wind has taken it so far.
//!
//! The wind changes (a gust, a weather coming and going), and `wind * time` is where the air would
//! be had this frame's wind blown since the clock began: ten minutes in, a wind rising by one metre
//! a second moves it by 600 metres, so all that drifts would leap across the picture for as long as
//! the wind changes, and the clouds kept from the frame before (clouds.rs) would never match. So the
//! live frames' winds are added up, each over its own frame, and the shaders read the sum
//! (`scene.carried`). Under a wind that never changes the two are the same, which is what a still
//! takes: it depends on no frame before it.
//!
//! What runs in rows (the waves on water, the swell over a field) keeps the heading of the wind it
//! began under: rows are laid out from the map's origin, so turning them with a weather's wind would
//! sweep them past any place far from it, many of them a frame.

/// The live frames' wind added up, and the clock it was added up to.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Carried {
    at: Option<f64>,
    by: [f64; 2],
    way: f64,
    /// The way what runs in rows runs, radians from +x towards +z.
    heading: f32,
}

impl Carried {
    /// As though `wind` (x, z, metres a second) had blown since the clock's 0.
    fn steady(wind: [f32; 2], time: f32) -> Carried {
        let heading = wind[1].atan2(wind[0]);
        let (wind, time) = (wind.map(f64::from), f64::from(time));
        Carried { at: Some(time), by: wind.map(|w| w * time), way: wind[0].hypot(wind[1]) * time, heading }
    }

    /// The live frame at `time` seconds under `wind`: carried on from the frame before it, or as a
    /// steady wind had it for the first, and where the clock went back.
    pub(crate) fn frame(&mut self, wind: [f32; 2], time: f32) -> [f32; 4] {
        *self = match self.at.map(|at| f64::from(time) - at) {
            Some(since) if since >= 0.0 => {
                let wind = wind.map(f64::from);
                Carried {
                    at: Some(f64::from(time)),
                    by: [self.by[0] + wind[0] * since, self.by[1] + wind[1] * since],
                    way: self.way + wind[0].hypot(wind[1]) * since,
                    heading: self.heading,
                }
            }
            _ => Carried::steady(wind, time),
        };
        self.uniform()
    }

    /// A still at `time` seconds under `wind`.
    pub(crate) fn still(wind: [f32; 2], time: f32) -> [f32; 4] {
        Carried::steady(wind, time).uniform()
    }

    /// `scene.carried`: xy how far along x and z, z how long its way was, metres; w the heading.
    fn uniform(&self) -> [f32; 4] {
        [self.by[0] as f32, self.by[1] as f32, self.way as f32, self.heading]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wind rising long after the clock began moves the air no faster than it blows, however late
    /// it is: `wind * time` would have it leap by hundreds of metres.
    #[test]
    fn a_rising_wind_never_makes_the_air_leap() {
        let mut carried = Carried::default();
        let dt = 1.0 / 60.0;
        let start = 1200.0f32;
        let mut last = carried.frame([2.5, 0.8], start);
        for k in 1..=300 {
            let speed = 2.5 + 4.0 * k as f32 / 300.0;
            let next = carried.frame([speed, 0.8], start + k as f32 * dt);
            let moved = (next[0] - last[0]).hypot(next[1] - last[1]);
            assert!(moved <= speed.hypot(0.8) * dt * 1.5, "frame {k}: carried {moved} m in a frame");
            assert!((next[2] - last[2] - moved).abs() < 1e-2, "its way grows by as much");
            assert_eq!(next[3], last[3], "what runs in rows keeps its heading");
            last = next;
        }
    }

    /// Under a wind that never changes a live frame is where a still is, and a clock gone back
    /// starts over from one.
    #[test]
    fn a_steady_wind_is_what_a_still_takes() {
        let wind = [1.5, -2.0];
        let mut carried = Carried::default();
        for k in 0..=600 {
            carried.frame(wind, k as f32 / 60.0);
        }
        let (live, still) = (carried.frame(wind, 10.0), Carried::still(wind, 10.0));
        assert!((0..3).all(|i| (live[i] - still[i]).abs() < 1e-3), "{live:?} for {still:?}");
        assert_eq!(carried.frame([3.0, 0.0], 2.0), Carried::still([3.0, 0.0], 2.0));
    }
}
