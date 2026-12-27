//! The clouds carried over, from inside `clouds`: what the light changed by from one frame to the next.
use super::*;

impl Seen {
    pub(crate) fn oracle_gain_to(&self, next: &Seen) -> [f32; 3] {
        self.gain_to(next)
    }
}
