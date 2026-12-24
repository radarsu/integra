//! The engine's own server, serving the toy: what `ig.server` (`../../../server`) is measured against.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    integra_server::main::<integra_toy::Toy>("www", "../../../../crates/toy/data")
}
