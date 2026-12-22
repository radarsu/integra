//! A run's shape, shared by `lit-integra` and `lit-bevy` (Godot's and Unreal's entries follow the
//! same plan in their own languages: lit-arena.md).
//!
//! Rendered frame `k` shows path frame `k mod F` (F = the path's length): the first
//! `warmup_loops` loops warm up, the next loop is measured, then the run writes its report and
//! exits. With `--shots <dir>` a run instead holds each shot frame for [`HOLD`] rendered frames
//! and writes the picture it asked for at [`SHOT_AT`] of them.

use std::path::PathBuf;

pub use integra_frame_native::{Recorder, cpu, machine, ms, stats, write_png, write_report};

/// Rendered frames each still is held for.
pub const HOLD: usize = 90;
/// The held frame whose picture is asked for (the rest give it time to come back).
pub const SHOT_AT: usize = 60;

pub struct Args {
    pub scene: PathBuf,
    /// Lamps lit: the scene's first N.
    pub lights: usize,
    pub out: Option<PathBuf>,
    /// Take the stills into this folder instead of timing.
    pub shots: Option<PathBuf>,
    pub warmup_loops: usize,
    /// Whether the window is shown (on a computer nobody is signed in to, a shown window is never
    /// repainted: the cube arena's note, ../native).
    pub visible: bool,
    /// Engine-specific variant name for the report (`--config`).
    pub config: String,
}

impl Args {
    pub fn parse() -> Args {
        let mut args = Args {
            scene: PathBuf::from("scene"),
            lights: 0,
            out: None,
            shots: None,
            warmup_loops: 1,
            visible: false,
            config: "matched".into(),
        };
        let mut it = std::env::args().skip(1);
        while let Some(a) = it.next() {
            let mut next = || it.next().unwrap_or_else(|| panic!("{a} takes a value"));
            match a.as_str() {
                "--scene" => args.scene = PathBuf::from(next()),
                "--lights" => args.lights = next().parse().expect("--lights is a count"),
                "--out" => args.out = Some(PathBuf::from(next())),
                "--shots" => args.shots = Some(PathBuf::from(next())),
                "--warmup-loops" => args.warmup_loops = next().parse().expect("--warmup-loops is a count"),
                "--visible" => args.visible = next().parse().expect("--visible is true or false"),
                "--config" => args.config = next(),
                other => panic!("unknown option {other}"),
            }
        }
        if let Some(dir) = &args.shots {
            std::fs::create_dir_all(dir).expect("the stills' folder");
        }
        args
    }
}

/// Which path frame each rendered frame shows, and what the run does with it.
#[derive(Clone, Debug)]
pub struct Plan {
    pub path_frames: usize,
    pub warmup: usize,
    pub shots: Option<Vec<usize>>,
}

impl Plan {
    pub fn new(args: &Args, path_frames: usize, shots: &[usize]) -> Plan {
        Plan {
            path_frames,
            warmup: args.warmup_loops * path_frames,
            shots: args.shots.as_ref().map(|_| shots.to_vec()),
        }
    }

    /// The path frame rendered frame `k` shows.
    pub fn view(&self, k: usize) -> usize {
        match &self.shots {
            Some(shots) => shots[(k / HOLD).min(shots.len() - 1)],
            None => k % self.path_frames,
        }
    }

    pub fn measuring(&self, k: usize) -> bool {
        self.shots.is_none() && k >= self.warmup && k < self.warmup + self.path_frames
    }

    /// Which still rendered frame `k` asks for, if any.
    pub fn shot(&self, k: usize) -> Option<usize> {
        let shots = self.shots.as_ref()?;
        (k % HOLD == SHOT_AT && k / HOLD < shots.len()).then_some(k / HOLD)
    }

    pub fn done(&self, k: usize) -> bool {
        match &self.shots {
            Some(shots) => k >= shots.len() * HOLD,
            None => k >= self.warmup + self.path_frames,
        }
    }
}

/// A still's file name.
pub fn shot_name(engine: &str, config: &str, lights: usize, frame: usize) -> String {
    format!("{engine}-{config}-l{lights}-f{frame:04}.png")
}
