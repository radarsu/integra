//! The web arena's handle on integra's side of every case (`js/run.mjs` drives it): the case list
//! with its parameters, and a workload per case, prepared and run from JavaScript one call at a
//! time, so what is timed runs wholly inside WebAssembly.

use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn error(message: &str);
}

/// Every case, as JSON (`[{ id, title, mechanism, params, agree }]`). The arena asks for them
/// first, so this is where a panic learns to say why on stderr (WebAssembly itself only traps,
/// which the arena reports as `unreachable`).
#[wasm_bindgen]
pub fn cases() -> String {
    std::panic::set_hook(Box::new(|panic| error(&panic.to_string())));
    serde_json::to_string(&crate::cases()).expect("cases serialise")
}

/// The game whose cases joined the engine's (`crate::join`, from the game's own module when it
/// starts), if any: the report names it, and the scoreboard holds the run to its guards.
#[wasm_bindgen]
pub fn game() -> Option<String> {
    crate::game().map(|g| g.name.to_owned())
}

/// Data the competitors' sides of a case need from integra's side (`cases::fixture_json`).
#[wasm_bindgen]
pub fn fixture_json(name: &str) -> String {
    crate::cases::fixture_json(name).unwrap_or_else(|| panic!("no fixture `{name}`"))
}

/// integra's workload for one case.
#[wasm_bindgen]
pub struct Workload(Box<dyn crate::Workload>);

#[wasm_bindgen]
impl Workload {
    #[wasm_bindgen(constructor)]
    pub fn new(id: &str) -> Workload {
        let case = crate::case(id).unwrap_or_else(|| panic!("no case `{id}`"));
        Workload((case.integra)(&case.params))
    }

    pub fn prepare(&mut self, runs: usize) {
        self.0.prepare(runs);
    }

    pub fn run(&mut self) -> f64 {
        self.0.run()
    }

    /// Its notes (`Workload::notes`), as JSON.
    pub fn notes(&self) -> Option<String> {
        self.0.notes().map(|n| n.to_string())
    }
}
