//! The Rust server of the toy, with a server's own options: what `server/interop_tests.blood` compares ours with, and
//! has in one fleet with ours.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    integra_server::main::<integra_toy::Toy>("toy/data", integra_toy::ROOT)
}
