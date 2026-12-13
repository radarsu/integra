//! The native arena on the engine's cases alone: integra against Bevy (see [`integra_bench::arena`]).
//!
//! ```text
//! integra-bench [--quick] [--case <id or glob>]... [--out <file.json>] [--list]
//! ```

fn main() {
    integra_bench::arena::main();
}
