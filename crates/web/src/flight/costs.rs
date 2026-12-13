//! What the parts of a frame cost, finer than its laps: each layer's share of a phase (a game's
//! `guides`, `layers`, `effects`, its interface's parts), for the flight log's `costs`.
//!
//! Timed on the wall clock ([`net::wall_ms`]), never on the page clock the journal answers: these
//! readings change nothing the client does, so a replay (`integra replay-client`) times the same
//! parts again on its own machine, and the journal neither holds nor needs them. In a browser the
//! clock is as coarse as the page's `performance.now()` (a tenth of a millisecond on a page that
//! is not cross-origin isolated): a part's cost is then right on average over many frames, not in
//! one. A frame's parts are counted from [`begin`] to [`take`]; nothing is timed while the flight
//! log is not written.

use std::cell::RefCell;

use serde_json::{Map, Value};

use crate::net;

/// A part that cost less than this in a frame is left out of its line, ms: it says nothing, and
/// every layer is timed.
const LEAST_MS: f64 = 0.01;

thread_local! {
    /// This frame's costs so far: (phase, part, ms), a part timed twice in a phase summed.
    static COSTS: RefCell<Vec<(&'static str, &'static str, f64)>> = const { RefCell::new(Vec::new()) };
}

/// Run `work`, adding what it took to `part` of `phase` in this frame's costs (only while the
/// flight log is written: else nothing is timed).
pub fn time<R>(phase: &'static str, part: &'static str, work: impl FnOnce() -> R) -> R {
    if !super::recording() {
        return work();
    }
    let start = net::wall_ms();
    let result = work();
    let spent = net::wall_ms() - start;
    if spent > 0.0 {
        COSTS.with(|costs| {
            let mut costs = costs.borrow_mut();
            match costs.iter_mut().find(|(p, n, _)| *p == phase && *n == part) {
                Some((_, _, ms)) => *ms += spent,
                None => costs.push((phase, part, spent)),
            }
        });
    }
    result
}

/// A frame starts: nothing is counted yet.
pub fn begin() {
    COSTS.with(|costs| costs.borrow_mut().clear());
}

/// This frame's costs for the flight log, by phase then part (ms; none under [`LEAST_MS`]), and
/// a fresh start for the next frame.
pub fn take() -> Option<Value> {
    let costs = COSTS.with(|costs| std::mem::take(&mut *costs.borrow_mut()));
    let mut phases = Map::new();
    for (phase, part, ms) in costs.into_iter().filter(|(_, _, ms)| *ms >= LEAST_MS) {
        let parts = phases.entry(phase).or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(parts) = parts {
            parts.insert(part.to_owned(), super::round(ms, 3).into());
        }
    }
    (!phases.is_empty()).then_some(Value::Object(phases))
}

/// A layer's name in the costs: its type's module and name (`danger::Danger`).
pub fn name_of<T: ?Sized>() -> &'static str {
    let full = std::any::type_name::<T>();
    let mut segments = full.rsplitn(3, "::");
    let (Some(name), Some(module)) = (segments.next(), segments.next()) else { return full };
    // `full` ends `module::name`: what is left of it from where `module` starts.
    &full[full.len() - name.len() - module.len() - 2..]
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Probe;

    #[test]
    fn a_layer_is_named_by_its_module_and_type() {
        assert_eq!(name_of::<Probe>(), "tests::Probe");
        assert_eq!(name_of::<u8>(), "u8");
    }

    #[test]
    fn a_part_timed_twice_is_summed_and_taken_once() {
        super::super::require();
        begin();
        for _ in 0..2 {
            time("guides", "a", || std::thread::sleep(std::time::Duration::from_millis(1)));
        }
        let costs = take().expect("costs");
        assert!(costs["guides"]["a"].as_f64().unwrap() >= 2.0);
        assert!(take().is_none());
    }
}
