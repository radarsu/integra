// The engine's own sources, their platform mathematics (whose last bits differ between machines) read as
// the kernel's, which the Blood port uses: everything else is compared bit for bit.
use std::{env, fs, path::Path};

fn main() {
    let from = Path::new("../../../crates/audio/src");
    println!("cargo:rerun-if-changed={}", from.display());
    let read = |name: &str| fs::read_to_string(from.join(format!("{name}.rs"))).unwrap();
    let mut out = String::new();
    for name in ["bank", "chain", "command", "director", "flac", "mixer", "pack", "probe", "spatial", "synth", "wav", "ways"] {
        let mut text = read(name);
        for f in ["sin", "cos", "tan", "acos", "exp", "exp2", "powf", "tanh"] {
            text = text.replace(&format!(".{f}("), &format!(".k_{f}("));
        }
        let text = text
            .replace("sort_unstable_by", "sort_by")
            .replace("crate::", "crate::audio::")
            .replace("#[cfg(feature = \"flac-encode\")]", "");
        let body: Vec<&str> = text.lines().filter(|l| !l.starts_with("//!")).collect();
        out += &format!("pub mod {name} {{\nuse crate::Kernel;\n{}\n}}\n", body.join("\n"));
    }
    out += &read("lib")
        .lines()
        .filter(|l| !l.starts_with("//!") && !l.starts_with("pub mod") && !l.starts_with("#[cfg"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("audio.rs"), out).unwrap();
}
