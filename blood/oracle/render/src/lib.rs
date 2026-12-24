//! The Rust renderer itself, with `probe` inside it: what `render/*_tests.blood` compare with, private parts
//! included. `cargo run -- <what> [directory]`; each `what` is a file of `probe/`.
#![allow(dead_code, unused_imports, clippy::all)]
include!(concat!(env!("OUT_DIR"), "/render/lib.rs"));
pub mod probe;
