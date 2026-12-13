//! Live data (`--live-data`): the server watches the game's data files (in `--data`) and hands
//! every change to the worlds it hosts, so they follow their files without a restart.
//!
//! A thread looks at the directories the game names (`Hosting::live_data`, relative to `--data`)
//! every [`POLL`], by each `.json` file's size and modification time. Once a change has stood
//! still for one look (an editor writes a file in steps), it reads every `.json` file of each
//! directory that changed and the simulation uses the game's [`LIVE_DATA_TOOL`] with them in
//! every hosted partition, logging what the game made of them. The op is recorded like any, so a
//! replay applies the same files at the same tick. A file that cannot be read now is tried again
//! at the next look.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use integra_kernel::{Command, LIVE_DATA_TOOL};

use crate::game::GameHandle;

/// How often the files are looked at.
const POLL: Duration = Duration::from_millis(400);

/// What a look saw of one file: its size and when it was last written.
type Seen = (u64, Option<SystemTime>);

/// Watch `dirs` under `root` and hand `game` each change, until its simulation is gone.
pub fn watch<C: Command>(root: PathBuf, dirs: Vec<&'static str>, game: GameHandle<C>) -> JoinHandle<()> {
    println!(
        "integra-server: live data from {} ({}): a changed file is applied with `{LIVE_DATA_TOOL}`",
        root.display(),
        dirs.join(", ")
    );
    std::thread::spawn(move || {
        let mut applied = look(&root, &dirs);
        let mut last = applied.clone();
        loop {
            std::thread::sleep(POLL);
            let now = look(&root, &dirs);
            let settled = now == last;
            last = now;
            if !settled || last == applied {
                continue;
            }
            let changed: BTreeSet<&str> = dirs
                .iter()
                .copied()
                .filter(|d| {
                    let of = |seen: &BTreeMap<String, Seen>| {
                        seen.iter().filter(|(p, _)| parent(p) == *d).map(|(p, s)| (p.clone(), *s)).collect::<Vec<_>>()
                    };
                    of(&last) != of(&applied)
                })
                .collect();
            let Some(files) = read(&root, &last, &changed) else { continue };
            match game.live_data(files) {
                Some(true) => {
                    let changed: Vec<&str> = changed.into_iter().collect();
                    println!("integra-server: live data changed in {}", changed.join(", "));
                    applied = last.clone();
                }
                Some(false) => {}
                None => return,
            }
        }
    })
}

/// Every `.json` file directly in each of `dirs` under `root`, by its path relative to `root`.
fn look(root: &Path, dirs: &[&str]) -> BTreeMap<String, Seen> {
    let mut seen = BTreeMap::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(root.join(dir)) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_file() && name.ends_with(".json") {
                seen.insert(format!("{dir}/{name}"), (meta.len(), meta.modified().ok()));
            }
        }
    }
    seen
}

/// The directory a path [`look`] made is in.
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The texts of the files of `changed` directories in `seen`, as the JSON object the tool takes;
/// `None` if one cannot be read now.
fn read(root: &Path, seen: &BTreeMap<String, Seen>, changed: &BTreeSet<&str>) -> Option<String> {
    let mut files = serde_json::Map::new();
    for path in seen.keys().filter(|p| changed.contains(parent(p))) {
        match fs::read_to_string(root.join(path)) {
            Ok(text) => {
                files.insert(path.clone(), text.into());
            }
            Err(e) => {
                eprintln!("integra-server: live data: cannot read {path} yet: {e}");
                return None;
            }
        }
    }
    Some(serde_json::Value::Object(files).to_string())
}
