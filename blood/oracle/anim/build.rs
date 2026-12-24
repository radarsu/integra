// The gait's sources without their module docs, which `include!` refuses: `src/moving.rs` takes them in to give
// them its own elementary functions.
use std::{env, fs, path::Path};
fn main() {
    let out = env::var("OUT_DIR").unwrap();
    for name in ["locomotion.rs", "figure.rs"] {
        let path = format!("../../../crates/model/src/anim/{name}");
        println!("cargo:rerun-if-changed={path}");
        let text: String =
            fs::read_to_string(&path).unwrap().lines().filter(|l| !l.starts_with("//!")).map(|l| format!("{l}\n")).collect();
        fs::write(Path::new(&out).join(name), text).unwrap();
    }
}
