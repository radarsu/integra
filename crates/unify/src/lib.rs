//! One build of every crate per checkout, whatever the command.
//!
//! Cargo turns on a dependency's features per command: those of the packages the command builds,
//! and for `cargo test` their dev-dependencies too. A third-party crate that one member's
//! dependencies use with a feature another member's do not is then built differently for
//! `cargo test -p shinobi-society` than for `cargo build -p integra-cli`, and so is every
//! workspace crate above it, the game included: two builds of the same sources, the second paid
//! in full each time an agent switches commands, and none of them shared through the compiler
//! cache, since workspace crates build incrementally.
//!
//! This crate asks for every such feature (its `Cargo.toml`), and every crate with no workspace
//! dependency of its own depends on it, so every native command turns them all on and builds each
//! crate one way. The browser's module is the one package built for wasm32, so its build has
//! nothing to share and is left as its own dependencies ask. It has nothing to call.
//! `scripts/features.py` names the dependencies whose features still differ between members, and
//! `scripts/check.py` runs it when a manifest changes.
