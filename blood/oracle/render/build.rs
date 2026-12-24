//! Lays the Rust renderer's sources out in `OUT_DIR` so that they can be this crate's own root: links to
//! every file, `lib.rs` without its inner documentation, which `include!` does not take, and each file that
//! `src/inside/` has one of the same name for as a copy with that one as its module `oracle`, which sees what the
//! file keeps to itself.
use std::path::{Path, PathBuf};

fn lay(from: &Path, inside: &Path, out: &Path) {
    std::fs::create_dir_all(out).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let (path, name) = (entry.path(), entry.file_name());
        if path.is_dir() {
            lay(&path, &inside.join(&name), &out.join(&name));
        } else if inside.join(&name).is_file() {
            let text = std::fs::read_to_string(&path).unwrap();
            let module = inside.join(&name);
            std::fs::write(out.join(&name), format!("{text}\n#[path = {module:?}]\npub(crate) mod oracle;\n")).unwrap();
        } else {
            std::os::unix::fs::symlink(path, out.join(name)).unwrap();
        }
    }
}

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let source = here.join("../../../crates/render/src").canonicalize().unwrap();
    let inside = here.join("src/inside");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("render");
    let _ = std::fs::remove_dir_all(&out);
    lay(&source, &inside, &out);
    let text = std::fs::read_to_string(source.join("lib.rs")).unwrap();
    let text: Vec<&str> = text.lines().filter(|l| !l.starts_with("//!")).collect();
    std::fs::remove_file(out.join("lib.rs")).unwrap();
    std::fs::write(out.join("lib.rs"), text.join("\n").replace("Tier::of(adapter)", "probe::tier(adapter)")).unwrap();
    println!("cargo:rerun-if-changed={}", source.display());
    println!("cargo:rerun-if-changed={}", inside.display());
}
