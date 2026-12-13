//! Standalone wasm32 cdylib linked with integra-math. See OPTIMIZATIONS.md for the build command.

mod common;

use std::cell::RefCell;

use common::{CASES, Mesh, Triangle, Vector};

#[derive(Default)]
struct Fixture {
    case: usize,
    mesh: Mesh,
    output: Vec<Vector>,
}

thread_local! {
    static FIXTURE: RefCell<Fixture> = RefCell::default();
}

#[unsafe(no_mangle)]
pub extern "C" fn setup(id: usize) -> usize {
    let case = CASES[id];
    let mesh = case.fixture();
    let output = case.verify(&mesh);
    FIXTURE.replace(Fixture { case: id, mesh, output });
    case.vertices()
}

#[unsafe(no_mangle)]
pub extern "C" fn positions() -> *const Vector {
    FIXTURE.with_borrow(|f| f.mesh.0.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn triangles() -> *const Triangle {
    FIXTURE.with_borrow(|f| f.mesh.1.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn triangle_count() -> usize {
    FIXTURE.with_borrow(|f| f.mesh.1.len())
}

#[unsafe(no_mangle)]
pub extern "C" fn output() -> *const Vector {
    FIXTURE.with_borrow(|f| f.output.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn run(candidate: bool, repeat: usize) {
    FIXTURE.with_borrow_mut(|Fixture { case, mesh, output }| {
        CASES[*case].run(mesh, output, candidate, repeat);
    });
}
