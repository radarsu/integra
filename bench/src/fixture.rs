//! What cases read from disk. The engine's own cases read only the bench's fixtures
//! ([`bytes`], [`text`], [`read`]: names under `bench/fixtures/`, small inputs the bench owns,
//! each with its source and terms in `fixtures/SOURCES.md`), so its arenas build and run without
//! any game. A game's cases, joined to the arenas by a [`crate::Game`], read the game's own data
//! through [`repo`]: paths relative to the repository root (`integra/`).
//!
//! Natively they are read from disk; in WebAssembly through `globalThis.integraBenchRead(path)`
//! (repository-relative), which the web arena (`js/run.mjs`) defines, so both arenas load the same
//! bytes.

/// Where the bench's fixtures are, relative to the repository root.
pub const DIR: &str = "bench/fixtures";

/// The bytes of fixture `name` (under [`DIR`]); panics when missing: a case cannot run without it.
pub fn bytes(name: &str) -> Vec<u8> {
    repo::bytes(&format!("{DIR}/{name}"))
}

pub fn text(name: &str) -> String {
    repo::text(&format!("{DIR}/{name}"))
}

/// Fixture `name` (under [`DIR`]), if it is there: a reader for loaders that follow references
/// from file to file (a gait style's clips).
pub fn read(name: &str) -> Option<Vec<u8>> {
    repo::read(&format!("{DIR}/{name}"))
}

/// Any file of the repository, by its path from the root: what a game's cases read its data by.
pub mod repo {
    /// The bytes of `path`; panics when missing: a case cannot run without it.
    pub fn bytes(path: &str) -> Vec<u8> {
        read(path).unwrap_or_else(|| panic!("fixture `{path}` not found"))
    }

    pub fn text(path: &str) -> String {
        String::from_utf8(bytes(path)).unwrap_or_else(|_| panic!("fixture `{path}` is not UTF-8"))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn read(path: &str) -> Option<Vec<u8>> {
        std::fs::read(super::root().join(path)).ok()
    }

    #[cfg(target_arch = "wasm32")]
    pub fn read(path: &str) -> Option<Vec<u8>> {
        use wasm_bindgen::prelude::*;
        #[wasm_bindgen]
        extern "C" {
            #[wasm_bindgen(js_namespace = globalThis, js_name = integraBenchRead)]
            fn integra_bench_read(path: &str) -> Option<Vec<u8>>;
        }
        integra_bench_read(path)
    }
}

/// The repository root (`integra/`): this crate's directory's parent, whichever program links it.
#[cfg(not(target_arch = "wasm32"))]
pub fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}
