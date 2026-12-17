//! Stamp a program with the git commit it was built from (`INTEGRA_COMMIT`), so the recordings and
//! stored worlds it writes name the build that can read them again (`integra_host::set_commit`).
//! `-dirty` is appended when the building workspace's sources or the engine's differ from that commit
//! (not a game's data, `data/` in its workspace: a program reads it when it runs, and its recordings
//! name it by fingerprint, `integra_data`). The engine may be a repository of its own beside the
//! game (a submodule): its changes count when the workspace's repository holds it. Builds outside
//! git get no stamp; `INTEGRA_COMMIT` set in the environment of the build wins over git.
//!
//! A game's program calls [`commit`] from its build script, and reads the stamp back with
//! `option_env!("INTEGRA_COMMIT")`. The stamp belongs in the leaf package that links the program
//! rather than in a library: re-running the build script (on a commit, a checkout, or any source
//! edit, which is what keeps `-dirty` true) then rebuilds only that small binary, which an edit
//! relinks anyway.

use std::path::{Path, PathBuf};
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").current_dir(root).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The workspace the building package belongs to: the nearest directory above its manifest whose
/// `Cargo.toml` declares `[workspace]`.
fn workspace() -> PathBuf {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo"));
    manifest
        .ancestors()
        .find(|dir| std::fs::read_to_string(dir.join("Cargo.toml")).is_ok_and(|t| t.contains("[workspace]")))
        .expect("the package is in a workspace")
        .to_path_buf()
}

/// Called from a build script: sets `INTEGRA_COMMIT` for the package's code, and tells cargo when
/// to run the script again.
pub fn commit() {
    println!("cargo:rerun-if-env-changed=INTEGRA_COMMIT");
    if let Ok(commit) = std::env::var("INTEGRA_COMMIT") {
        println!("cargo:rustc-env=INTEGRA_COMMIT={commit}");
        return;
    }
    let workspace = workspace();
    let Some(commit) = git(&workspace, &["rev-parse", "HEAD"]) else {
        return;
    };
    // What moves HEAD (works in a worktree too, where `.git` is a file and the refs are shared):
    // the files that exist (a missing one would make cargo re-run this every build; a branch's
    // ref may be packed, and the reflog changes on every commit and checkout either way).
    let path = |p: Option<String>| p.map(|p| workspace.join(p));
    let git_dir = path(git(&workspace, &["rev-parse", "--git-dir"]));
    let common = path(git(&workspace, &["rev-parse", "--git-common-dir"]));
    let mut watched = Vec::new();
    if let Some(dir) = &git_dir {
        watched.extend(["HEAD", "index", "logs/HEAD"].map(|f| dir.join(f)));
    }
    if let Some(dir) = &common {
        watched.push(dir.join("packed-refs"));
        if let Some(branch) = git(&workspace, &["symbolic-ref", "-q", "HEAD"]) {
            watched.push(dir.join(branch));
        }
    }
    for file in watched.iter().filter(|f| f.exists()) {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    // Sources, so the dirty flag follows edits: the workspace's files but its data (whose edits
    // rebuild nothing), its build output and its hidden files; and the engine's crates.
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let engine = engine.canonicalize().unwrap_or(engine);
    let mut sources: Vec<PathBuf> = std::fs::read_dir(&workspace)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            name != "data" && name != "target" && !name.to_string_lossy().starts_with('.')
        })
        .map(|entry| entry.path())
        .collect();
    if !engine.starts_with(&workspace) {
        sources.extend(["crates", "Cargo.toml", "Cargo.lock"].map(|s| engine.join(s)));
    }
    for source in &sources {
        println!("cargo:rerun-if-changed={}", source.display());
    }
    // The engine beside the workspace counts when the workspace's repository holds it (a folder, or
    // a submodule, which `status` reports modified while it has changes of its own).
    let engine = engine.to_string_lossy().into_owned();
    let mut status = vec!["--no-optional-locks", "status", "--porcelain", "--", ".", ":(exclude)data/*"];
    let top = git(&workspace, &["rev-parse", "--show-toplevel"]).map(PathBuf::from);
    if top.is_some_and(|top| Path::new(&engine).starts_with(top)) && !Path::new(&engine).starts_with(&workspace) {
        status.push(&engine);
    }
    let dirty = git(&workspace, &status).is_none_or(|s| !s.is_empty());
    println!("cargo:rustc-env=INTEGRA_COMMIT={commit}{}", if dirty { "-dirty" } else { "" });
}
