//! Standalone SIMD128 build of the depth-sort arena for V8 (`js/depth_sort.mjs`): the same
//! fixtures, kernels and engines as the native arena. See `bench/optimizations/sorting.md`.

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod engines;
#[allow(dead_code)]
mod kernels;
#[allow(dead_code)]
mod lab;
mod previous;
#[path = "../../../../crates/render/src/sort.rs"]
mod production;

use common::{Key, Scratch, fixture, oracle, special};
use engines::{BASE, RESEARCH, check};

struct State {
    input: Vec<Key>,
    expected: Vec<Key>,
    keys: Vec<Key>,
    scratches: Vec<Scratch>,
    distribution: usize,
}

static mut STATE: Option<State> = None;

fn state() -> &'static mut State {
    // SAFETY: the module is single-threaded and every export finishes before the next begins, so
    // no two references to the state are ever live at once.
    let state = unsafe { &mut *&raw mut STATE };
    state.get_or_insert_with(|| State {
        input: Vec::new(),
        expected: Vec::new(),
        keys: Vec::new(),
        scratches: (0..BASE.len() + RESEARCH.len()).map(|_| Scratch::new()).collect(),
        distribution: 0,
    })
}

fn engine(index: usize) -> (&'static str, common::Sorter, engines::Contract) {
    if index < BASE.len() { BASE[index] } else { RESEARCH[index - BASE.len()] }
}

#[unsafe(no_mangle)]
pub extern "C" fn engine_count() -> usize {
    BASE.len() + RESEARCH.len()
}

/// Builds the fixture and its expected order; returns a pointer to the fixture's pairs.
#[unsafe(no_mangle)]
pub extern "C" fn load_fixture(distribution: usize, n: usize) -> *const Key {
    let state = state();
    fixture(distribution, n, &mut state.input);
    state.expected = oracle(&state.input);
    state.distribution = distribution;
    state.input.as_ptr()
}

/// The expected order of the loaded fixture.
#[unsafe(no_mangle)]
pub extern "C" fn expected_pointer() -> *const Key {
    state().expected.as_ptr()
}

/// Sorts the fixture once with `engine` and checks its order: 1 integra's order exactly, 2 the
/// engine's own contract, 0 neither.
#[unsafe(no_mangle)]
pub extern "C" fn check_engine(index: usize) -> u32 {
    let state = state();
    let (_, sort, contract) = engine(index);
    common::run(sort, &state.input, &mut state.keys, &mut state.scratches[index], 1);
    match check(contract, &state.input, &state.expected, &state.keys, special(state.distribution)) {
        Ok(true) => 1,
        Ok(false) => 2,
        Err(_) => 0,
    }
}

/// `runs` times: restore the fixture, sort it with `engine`.
#[unsafe(no_mangle)]
pub extern "C" fn run(index: usize, runs: usize) {
    let state = state();
    common::run(engine(index).1, &state.input, &mut state.keys, &mut state.scratches[index], runs);
}

#[unsafe(no_mangle)]
pub extern "C" fn verify_checksum() -> u64 {
    let mut scratch = Vec::new();
    common::checksum(|keys| production::stable_descending(keys, &mut scratch))
}
