//! # integra-bench
//!
//! Performance guards: every engine mechanism that a competitor also has, timed on the same work
//! in each engine's own idiom, so we always know where integra stands and a change that loses
//! the lead fails.
//!
//! Two arenas, each comparing like with like:
//!
//! - **native** ([`arena`], `src/main.rs`): integra against Bevy, both Rust, both built with the
//!   engine's shipping release profile, in one process.
//! - **web** (`js/run.mjs`): this crate compiled to WebAssembly (what the browser client runs)
//!   against three.js and PlayCanvas, in one Node (V8) process.
//!
//! A case is a [`Case`]: an id, what it measures, its sizes (read by every engine's side, so the
//! work is the same) and how the engines' results must agree. Each engine's side of it is a
//! [`Workload`]: set up once (untimed), then [`Workload::run`] repeatedly (timed), each run
//! returning a check value that proves the work was done and was the same work.
//!
//! Sizes are those of the game the engine is built for, where it has them: a village holds a few
//! thousand entities, 20 to 100 figures on screen, thousands of scattered props, a 257² map; and
//! real content (a sculpted body, captured motion, a valley's terrain, a HUD's font) is used
//! wherever the bench owns a fixture of it ([`fixture`]). The engine's cases need nothing from a
//! game. A game's own cases, timed on its live content (its village, its HUD, its effects), join
//! both arenas through a [`Game`], from a program of the game's own that links this crate (see
//! `docs/architecture/performance-guards.md`).

#[cfg(not(target_arch = "wasm32"))]
pub mod arena;
pub mod cases;
pub mod fixture;
#[cfg(not(target_arch = "wasm32"))]
pub mod harness;
#[cfg(target_arch = "wasm32")]
mod wasm;

#[cfg(not(target_arch = "wasm32"))]
pub mod bevy;

use serde::Serialize;

/// One engine's side of a case: everything it needs is built when it is made (not timed);
/// [`Workload::run`] is what is timed.
pub trait Workload {
    /// Get the inputs of the next `runs` runs ready, untimed. Workloads whose run leaves them as
    /// they found it ignore this; those that consume their input (despawning entities, loading a
    /// world) build that many fresh inputs here.
    fn prepare(&mut self, _runs: usize) {}

    /// One timed run. Returns a check value (a count, a sum of what was computed): every engine
    /// must give the same one, within the case's [`Agree`] rule, or the case is refused.
    fn run(&mut self) -> f64;

    /// What this engine's side found about its own work besides the check value, where engines
    /// may differ and the difference is the point (how often a walker ended inside a wall), for
    /// the scoreboard to show next to its timing. Measured at setup, never timed.
    fn notes(&self) -> Option<serde_json::Value> {
        None
    }
}

/// How the engines' check values must agree before their timings count.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case", tag = "rule", content = "tolerance")]
pub enum Agree {
    /// Exactly the same value (counts).
    Exact,
    /// Within this fraction of integra's value (sums of floats computed in another order).
    Relative(f64),
}

impl Agree {
    pub fn check(self, integra: f64, other: f64) -> Result<(), String> {
        let ok = match self {
            Agree::Exact => integra == other,
            Agree::Relative(tolerance) => (integra - other).abs() <= tolerance * integra.abs().max(1e-9),
        };
        if ok { Ok(()) } else { Err(format!("check value {other} where integra has {integra} ({self:?})")) }
    }
}

/// A case: one mechanism, one workload, timed in every engine that has the mechanism.
#[derive(Clone, Serialize)]
pub struct Case {
    /// `group.name`, e.g. `ecs.spawn`. Guards (`guards.json`) are keyed by it.
    pub id: &'static str,
    /// What is measured, in a line.
    pub title: &'static str,
    /// The integra crate whose mechanism it is.
    pub mechanism: &'static str,
    /// Sizes every engine's side reads, so they do the same work.
    pub params: serde_json::Value,
    pub agree: Agree,
    #[serde(skip)]
    pub integra: fn(&serde_json::Value) -> Box<dyn Workload>,
}

impl Case {
    pub fn param(&self, name: &str) -> usize {
        param(&self.params, name)
    }
}

/// A numeric parameter of a case (panics when missing: a case and its sides disagree).
pub fn param(params: &serde_json::Value, name: &str) -> usize {
    params.get(name).and_then(serde_json::Value::as_u64).unwrap_or_else(|| panic!("case parameter `{name}`")) as usize
}

/// Every case, in report order: the engine's, then the joined game's ([`join`]).
pub fn cases() -> Vec<Case> {
    let mut all = cases::all();
    if let Some(game) = game() {
        all.extend((game.cases)());
    }
    all
}

/// A game's own cases, timed on its live content, joined to both arenas by a program of the game
/// that links this crate: its native arena calls [`join`] and then [`arena::main`], its
/// WebAssembly module calls [`join`] when it starts. Every report names it, and the scoreboard
/// then holds the run to the guards `guards.json` gives that game (`"game": name`).
pub struct Game {
    /// The game's name, as `guards.json` gives it (`"shinobi-society"`).
    pub name: &'static str,
    /// Its cases (ids of its own, in the engine's `group.name` form).
    pub cases: fn() -> Vec<Case>,
    /// Data its cases' competitor sides need from integra's side, by name, as
    /// [`cases::fixture_json`] answers the engine's.
    pub fixture_json: fn(&str) -> Option<String>,
    /// Bevy's side of its cases, where Bevy has one, as [`bevy::workload`] answers the engine's.
    #[cfg(not(target_arch = "wasm32"))]
    pub bevy: fn(&str, &serde_json::Value) -> Option<Box<dyn Workload>>,
}

static GAME: std::sync::OnceLock<&'static Game> = std::sync::OnceLock::new();

/// Join `game`'s cases to the arenas: once, before anything is listed or measured. Panics when a
/// game was joined already, or when one of its case ids is the engine's.
pub fn join(game: &'static Game) {
    let engine: Vec<&str> = cases::all().iter().map(|c| c.id).collect();
    if let Some(clash) = (game.cases)().iter().find(|c| engine.contains(&c.id)) {
        panic!("{}'s case `{}` has an engine case's id", game.name, clash.id);
    }
    if GAME.set(game).is_err() {
        panic!("a game joined the arenas already");
    }
}

/// The game joined to the arenas, if any.
pub fn game() -> Option<&'static Game> {
    GAME.get().copied()
}

pub fn case(id: &str) -> Option<Case> {
    cases().into_iter().find(|c| c.id == id)
}

/// A tiny deterministic generator for synthetic inputs (the same numbers in every engine's
/// side: `js/harness.mjs` has the same one).
#[derive(Clone)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Rng {
        Rng(seed)
    }

    /// Mulberry32: uniform in `[0, 1)`.
    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        ((t ^ (t >> 14)) as f64) / 4_294_967_296.0
    }

    pub fn range(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next()
    }

    /// Uniform in `[0, n)`.
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f64) as usize).min(n - 1)
    }

    /// A shuffled `0..n` (Fisher–Yates).
    pub fn permutation(&mut self, n: usize) -> Vec<usize> {
        let mut out: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            out.swap(i, self.below(i + 1));
        }
        out
    }
}
