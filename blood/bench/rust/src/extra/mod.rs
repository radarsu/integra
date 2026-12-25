//! What a tick or a frame spends its time on and the arena has no case of. `../../../<file>.blood` has the same
//! names, sizes and seeds.

use serde_json::Value;

use crate::{Agree, Case, Workload};

mod ground;
mod held;
mod land;
mod play;
mod render;
mod shown;
mod worn;

pub fn cases() -> Vec<Case> {
    [held::cases(), play::cases(), ground::cases(), render::cases(), worn::cases(), shown::cases(), land::cases()].concat()
}

/// A case of this port's own.
fn case(id: &'static str, title: &'static str, mechanism: &'static str, params: Value, integra: fn(&Value) -> Box<dyn Workload>) -> Case {
    Case { id, title, mechanism, params, agree: Agree::Exact, integra }
}

/// As much of a hash as a check value holds exactly.
fn checked(hash: u64) -> f64 {
    (hash >> 12) as f64
}

/// All of `bytes` as one number.
fn digest(bytes: &[u8]) -> u64 {
    let words = bytes.chunks(8).map(|word| word.iter().rev().fold(0, |x, &byte| x << 8 | u64::from(byte)));
    words.fold(bytes.len() as u64, mixed)
}

/// A running mix of what was made: cheap beside making it, and every bit of it counts.
fn mixed(sum: u64, x: u64) -> u64 {
    (sum ^ x).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29)
}
