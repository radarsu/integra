// The Rust sources as they are, but for the standard library's `exp`, `powf`, `hypot` and `sin_cos`, which are
// the platform's: they become the engine's own (`Same` in main.rs), as the Blood port has them, so the
// hashes can be exact.
use std::{env, fs, path::Path};
fn same(path: &str) -> String {
    println!("cargo:rerun-if-changed={path}");
    let mut text: String = fs::read_to_string(path).unwrap().lines().filter(|l| !l.starts_with("//!")).map(|l| format!("{l}\n")).collect();
    for f in ["exp()", "exp2()", "powf(", "sin_cos()", "atan2(", "hypot(", "ln()"] { text = text.replace(&format!(".{f}"), &format!(".same_{f}")) }
    text.replace("crate::", "crate::feel::")
}
fn main() {
    let mut feel = String::new();
    for m in ["attenuation", "camera", "dilation", "ease", "flash", "noise", "profile", "screen", "spring", "trauma"] {
        feel += &format!("pub mod {m} {{ use crate::Same as _;\n{} }}\n", same(&format!("../../../crates/feel/src/{m}.rs")));
    }
    let lib = same("../../../crates/feel/src/lib.rs");
    feel += &lib[lib.find("pub use").unwrap()..lib.find("#[cfg(test)]").unwrap()];
    let out = env::var("OUT_DIR").unwrap();
    fs::write(Path::new(&out).join("feel.rs"), feel).unwrap();
}
