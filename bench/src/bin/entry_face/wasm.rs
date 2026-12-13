//! Standalone wasm32 cdylib. Build and run as shown in OPTIMIZATIONS.md.
mod common;

use std::cell::RefCell;

use common::{Output, Query};

#[derive(Default)]
struct Fixture {
    queries: Vec<Query>,
    output: Vec<Output>,
}

thread_local! {
    static FIXTURE: RefCell<Fixture> = RefCell::default();
}

#[unsafe(no_mangle)]
pub extern "C" fn verify() -> u64 {
    common::verify().1
}

#[unsafe(no_mangle)]
pub extern "C" fn setup(case: usize, count: usize) {
    assert!(common::CASES.get(case).is_some() && common::COUNTS.contains(&count));
    FIXTURE.replace(Fixture { queries: common::fixture(case, count), output: vec![[0.0; 7]; count] });
}

#[unsafe(no_mangle)]
pub extern "C" fn queries() -> *const Query {
    FIXTURE.with_borrow(|f| f.queries.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn output() -> *const Output {
    FIXTURE.with_borrow(|f| f.output.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn run(current: bool, repeat: usize) {
    FIXTURE.with_borrow_mut(|Fixture { queries, output }| common::run(queries, output, repeat, current));
}
