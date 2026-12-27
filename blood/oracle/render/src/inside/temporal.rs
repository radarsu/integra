//! The history, from inside `temporal`: how much lightning lights it up by.
use super::*;

impl Seen {
    pub(crate) fn oracle_relit(&self, next: &Seen) -> f32 {
        self.relit(next)
    }
}
