//! Stamp a program with the git commit it was built from (`INTEGRA_COMMIT`), so the recordings and
//! stored worlds it writes name the build that can read them again (`integra_host::set_commit`).
//! `-dirty` is appended when the engine's or the games' sources differ from that commit (not a
//! game's data, `games/<game>/data`: a program reads it when it runs, and its recordings name it by
//! fingerprint, `integra_data`). Builds outside git get no stamp; `INTEGRA_COMMIT` set in the environment of the build wins over git.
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
    // Sources, so the dirty flag follows edits: everything in each game's directory but its data,
    // whose edits rebuild nothing.
    let mut sources: Vec<PathBuf> = ["crates", "Cargo.toml", "Cargo.lock"].map(|s| workspace.join(s)).into();
    for game in std::fs::read_dir(workspace.join("games")).into_iter().flatten().flatten() {
        let entries = std::fs::read_dir(game.path()).into_iter().flatten().flatten();
        sources.extend(entries.filter(|entry| entry.file_name() != "data").map(|entry| entry.path()));
    }
    for source in &sources {
        println!("cargo:rerun-if-changed={}", source.display());
    }
    let status = ["--no-optional-locks", "status", "--porcelain", "--", "crates", "games", "Cargo.toml", "Cargo.lock"];
    let status = [&status[..], &[":(exclude)games/*/data/*"]].concat();
    let dirty = git(&workspace, &status).is_none_or(|s| !s.is_empty());
    println!("cargo:rustc-env=INTEGRA_COMMIT={commit}{}", if dirty { "-dirty" } else { "" });
}
