//! The wheel reduced to steps ([`WheelSteps`]).

/// How far the wheel turns, in CSS pixels (`WheelEvent.deltaY`), for each step after the first in
/// one turn of it ([`WheelSteps`]): about a notch of an ordinary wheel. The first step comes at half
/// of it, so a single notch always steps once. A line or a page of a wheel that counts in those
/// (`deltaMode`) is one step's turn.
pub const WHEEL_STEP_PX: f64 = 100.0;
/// How long the wheel must rest (milliseconds) before what it turned since is forgotten: a turn
/// too small to step never adds to the next one.
pub const WHEEL_REST_MS: f64 = 250.0;

/// The wheel reduced to steps (a wheel's pages, a zoom), by how far it turned rather than how
/// many events the browser sent: a fine wheel or a touchpad sends many small ones for a notch, a
/// smoothing driver ends a notch with a twitch back, and a sideways scroll sends `deltaY` 0. Within
/// one turn (one way, no rest of [`WHEEL_REST_MS`]) the first step comes at half of
/// [`WHEEL_STEP_PX`] and every next one a whole of it later; one event steps once at most, so a
/// notch bigger than a step is still one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelSteps {
    /// How far this turn has gone since its last step (pixels, its own way), and that way.
    travel: f64,
    way: f64,
    /// When the wheel last moved (milliseconds; none yet: `None`).
    at_ms: Option<f64>,
}

impl WheelSteps {
    /// The wheel turned `delta_y` pixels (> 0 down) at `at_ms`: the step it makes (-1, 0 or 1).
    pub fn turn(&mut self, delta_y: f64, at_ms: f64) -> i32 {
        if delta_y == 0.0 || !delta_y.is_finite() {
            return 0;
        }
        let way = delta_y.signum();
        let rested = self.at_ms.is_none_or(|last| at_ms - last > WHEEL_REST_MS);
        if rested || way != self.way {
            self.travel = 0.0;
            self.way = way;
        }
        self.at_ms = Some(at_ms);
        self.travel += delta_y.abs();
        if self.travel < WHEEL_STEP_PX / 2.0 {
            return 0;
        }
        self.travel = WHEEL_STEP_PX / 2.0 - WHEEL_STEP_PX;
        way as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The steps a run of wheel events (pixels, milliseconds) makes.
    fn steps(events: &[(f64, f64)]) -> Vec<i32> {
        let mut wheel = WheelSteps::default();
        events.iter().map(|&(delta, at)| wheel.turn(delta, at)).filter(|&s| s != 0).collect()
    }

    #[test]
    fn a_notch_steps_once_however_the_browser_sends_it() {
        let notch = WHEEL_STEP_PX;
        assert_eq!(steps(&[(notch, 0.0)]), [1], "one event a notch");
        assert_eq!(steps(&[(-notch * 1.5, 0.0)]), [-1], "a notch bigger than a step is still one");
        let fine: Vec<_> = (0..8).map(|i| (notch / 8.0, i as f64)).collect();
        assert_eq!(steps(&fine), [1], "a fine wheel's eighths of a notch");
        let twitch = [(notch * 0.7, 0.0), (notch * 0.3, 8.0), (-notch * 0.05, 16.0)];
        assert_eq!(steps(&twitch), [1], "a smoothing driver's notch ending in a twitch back");
        assert_eq!(steps(&[(0.0, 0.0), (0.0, 1.0)]), Vec::<i32>::new(), "a sideways scroll is no step");
    }

    #[test]
    fn notches_one_after_another_step_each_and_a_soft_turn_never_adds_to_the_next() {
        let notch = WHEEL_STEP_PX;
        let spun: Vec<_> = (0..5).map(|i| (notch, i as f64 * 20.0)).collect();
        assert_eq!(steps(&spun), [1; 5], "spun fast: a step a notch");
        assert_eq!(steps(&[(notch, 0.0), (-notch, 20.0), (notch, 40.0)]), [1, -1, 1], "back and forth");
        let soft = notch / 2.0 - 1.0;
        assert_eq!(steps(&[(soft, 0.0)]), Vec::<i32>::new(), "a touch too soft to step");
        let later = WHEEL_REST_MS + 1.0;
        assert_eq!(steps(&[(soft, 0.0), (soft, later), (soft, 2.0 * later)]), Vec::<i32>::new(), "and none adds up");
        let swipe: Vec<_> = (0..30).map(|i| (notch / 10.0, i as f64 * 8.0)).collect();
        assert_eq!(steps(&swipe), [1; 3], "a long swipe: the first at half a step, then a step's turn each");
    }
}
