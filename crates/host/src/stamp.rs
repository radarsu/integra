//! Which build this is: the git commit the running program was built from, written into every
//! recording and stored world so that one refused by a later build can name the build that reads
//! it (`base run --at <commit> cargo run --bin integra -- replay <run>`).
//!
//! A library cannot know its program's commit without rebuilding whenever the tree changes, so
//! the program tells it: a game's binary stamps itself at build time (its `build.rs` sets
//! `INTEGRA_COMMIT`) and calls [`set_commit`] first thing. Unset, the commit is unknown (`null`).

use std::sync::OnceLock;

static COMMIT: OnceLock<Option<&'static str>> = OnceLock::new();

/// Record the commit this program was built from (`-dirty` appended when its sources differed
/// from it). Only the first call counts.
pub fn set_commit(commit: Option<&'static str>) {
    let _ = COMMIT.set(commit.filter(|c| !c.is_empty()));
}

/// The commit set by [`set_commit`], if any.
pub fn commit() -> Option<&'static str> {
    COMMIT.get().copied().flatten()
}

/// What to tell someone holding a file this build refuses: the commit that wrote it and the
/// command that opens it with that build (`args`: the `integra` arguments, e.g. `replay runs/m1`).
pub fn open_with(commit: Option<&str>, args: &str) -> String {
    match commit {
        None => "the commit that wrote it is unknown".to_string(),
        Some(commit) => {
            let clean = commit.strip_suffix("-dirty");
            let rev = clean.unwrap_or(commit);
            let caveat =
                if clean.is_some() { " (it was built with uncommitted changes, so that build may differ)" } else { "" };
            format!(
                "it was written by commit {commit}; open it with that build: `base run --at {rev} cargo run --bin integra -- {args}`{caveat}"
            )
        }
    }
}
