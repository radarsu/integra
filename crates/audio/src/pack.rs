//! A game's recordings packed for a client that fetches them (`integra sound pack`): each a FLAC
//! file named by its content's hash (so a browser keeps it for good), and a small manifest saying
//! which file is which recording and how long each is, so a [`crate::Bank`] can be checked and
//! played before any of them has been fetched.
//!
//! ```text
//! <out>/manifest.json   {"version": 1, "recordings": {"<name>": {"file", "bytes", "source", "channels", "rate", "frames"}}}
//! <out>/<name with / as ->.<content hash>.flac
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::bank::Recorded;

/// The manifest's format; a manifest of another is refused.
pub const VERSION: u32 = 1;
/// Where in a game's web root its pack is served from.
pub const DIR: &str = "assets/sounds";

/// The manifest.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pack {
    pub version: u32,
    pub recordings: BTreeMap<String, Packed>,
}

/// One recording in the pack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Packed {
    /// Its file, beside the manifest.
    pub file: String,
    /// The file's size.
    pub bytes: u64,
    /// The hash of the master it was encoded from (FNV-1a 64, hex): a pack step encodes only
    /// what changed.
    pub source: String,
    #[serde(flatten)]
    pub recorded: Recorded,
}

impl Pack {
    /// Every recording by name, as a library knows them (`Library::recordings`).
    pub fn recorded(&self) -> BTreeMap<String, Recorded> {
        self.recordings.iter().map(|(name, packed)| (name.clone(), packed.recorded)).collect()
    }

    /// The manifest of another format is an error.
    pub fn check(self) -> Result<Pack, String> {
        if self.version != VERSION {
            return Err(format!("sound pack version {} (this build reads {VERSION}): pack it again", self.version));
        }
        Ok(self)
    }
}

/// Every master under `dir` (16-bit WAV files, in folders), each by the name a library knows its
/// recording by: its path under `dir`, without `.wav`, `/` between folders (`<group>/<name>`),
/// in name order. What a pack is made of, and what tools that have the masters on disk play.
pub fn masters(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    fn walk(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
        for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
            if path.is_dir() {
                walk(&path, found)?;
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")) {
                found.push(path);
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(dir, &mut found)?;
    let mut masters: Vec<(String, PathBuf)> = found
        .into_iter()
        .map(|path| {
            let name = path.strip_prefix(dir).expect("found under it").with_extension("");
            let name = name.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            (name, path)
        })
        .collect();
    masters.sort();
    Ok(masters)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masters_are_named_by_their_folder_and_file_in_name_order() {
        let dir = std::env::temp_dir().join(format!("integra-audio-masters-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for file in ["steps/grass.wav", "steps/stone.WAV", "air/wind/gust.wav", "notes.txt"] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
        let names: Vec<String> = masters(&dir).unwrap().into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["air/wind/gust", "steps/grass", "steps/stone"]);
        assert!(masters(&dir.join("none")).is_err(), "a directory that is not there");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
