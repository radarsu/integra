//! Standalone wasm32 cdylib. Build and run as shown in OPTIMIZATIONS.md.

#![allow(dead_code)]
mod common;

use std::cell::RefCell;

use common::layout::{self, Query32};
use common::{Query, run, width};

#[derive(Default)]
struct Fixture {
    queries: Vec<Query>,
    padded: Vec<Query32>,
    output: Vec<u32>,
}

thread_local! {
    static FIXTURE: RefCell<Fixture> = RefCell::default();
}

#[unsafe(no_mangle)]
pub extern "C" fn verify() {
    common::verify_exceptional();
}

#[unsafe(no_mangle)]
pub extern "C" fn setup(op: usize, case: usize, count: usize) {
    let queries = common::fixture(case, count);
    FIXTURE.replace(Fixture { padded: layout::fixture(&queries), queries, output: vec![0; count * width(op)] });
}

#[unsafe(no_mangle)]
pub extern "C" fn queries() -> *const Query {
    FIXTURE.with_borrow(|f| f.queries.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn output() -> *const u32 {
    FIXTURE.with_borrow(|f| f.output.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn measure(op: usize, current: bool, repeat: usize) {
    FIXTURE.with_borrow_mut(|Fixture { queries, output, .. }| run(op, current, queries, output, repeat));
}

/// Bevy's layout transplanted into integra (`layout.rs`).
#[unsafe(no_mangle)]
pub extern "C" fn measure_layout(op: usize, repeat: usize) {
    FIXTURE.with_borrow_mut(|Fixture { padded, output, .. }| layout::run(op, padded, output, repeat));
}

/// Containment in Bevy's compiled shape on integra's box.
#[unsafe(no_mangle)]
pub extern "C" fn measure_packed(repeat: usize) {
    FIXTURE.with_borrow_mut(|Fixture { queries, output, .. }| layout::run_packed(queries, output, repeat));
}
