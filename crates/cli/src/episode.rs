//! `integra episode` (also `integra battle`): what happened in a recorded episode, a fight say, as
//! the game's chronicler (`Observed::chronicler`) tells it.
//!
//! A server keeps every episode it keeps with its run: a line of `episodes.jsonl` (who, when,
//! what it was) and its chronicle, `episodes/<id>.jsonl`, a line for each thing that happened in
//! it. Without an id this lists a run's episodes; with one it reads that chronicle and prints what
//! the chronicler sums it up to (`Chronicler::summarize`), and every line too with `--events`.
//!
//! A chronicle the run does not hold (an episode the server did not keep, a run recorded before
//! chronicles, or `--replay` to see what this build makes of it) is made again: the recording is
//! replayed from the tick before the episode began to [`AFTER`] past its last blow (or over
//! `--from`/`--to`) through the chronicler, which reads only what the simulation made, so the
//! lines are the ones the server would have written with this build's rules.

use std::path::{Path, PathBuf};

use integra_host::Run;
use integra_kernel::{Chronicle, Observed};
use serde_json::{Value, json};

/// How far past an episode's last moment a replay goes, in seconds: long enough for everyone in
/// it to have left it.
pub const AFTER: u64 = 20;
/// The file of a run's kept episodes, and the directory of their chronicles (as the server
/// writes them).
const EPISODES_FILE: &str = "episodes.jsonl";
const CHRONICLES_DIR: &str = "episodes";

#[derive(clap::Args)]
pub struct EpisodeArgs {
    /// A server's recording of one partition (`runs/session-<t>/<partition>`).
    pub run: PathBuf,
    /// The episode (its `id` in `episodes.jsonl`); without one, the run's episodes are listed.
    pub id: Option<u64>,
    /// Every line of the chronicle too, not only the summary.
    #[arg(long)]
    pub events: bool,
    /// Make the chronicle again by replaying the recording, even where the run holds one.
    #[arg(long)]
    pub replay: bool,
    /// Replay from this tick (default: the tick before the episode began).
    #[arg(long)]
    pub from: Option<u64>,
    /// Replay to this tick (default: `AFTER` seconds past the episode's last moment).
    #[arg(long)]
    pub to: Option<u64>,
}

/// The run's kept episodes, as the server wrote them.
fn listed(run: &Path) -> Vec<Value> {
    std::fs::read_to_string(run.join(EPISODES_FILE))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn chronicle_path(run: &Path, id: u64) -> PathBuf {
    run.join(CHRONICLES_DIR).join(format!("{id}.jsonl"))
}

pub fn run<G: Observed>(args: EpisodeArgs) -> Result<Value, String> {
    let episodes = listed(&args.run);
    let Some(id) = args.id else {
        let hz = G::TICK_HZ as f64;
        let rows: Vec<Value> = episodes
            .iter()
            .map(|e| {
                let id = e.get("id").and_then(Value::as_u64).unwrap_or(0);
                let started = e.get("started").and_then(Value::as_u64).unwrap_or(0);
                let ticks = e.get("ended").and_then(Value::as_u64).unwrap_or(started).saturating_sub(started);
                let about: Value = e
                    .get("about")
                    .and_then(Value::as_str)
                    .and_then(|a| serde_json::from_str(a).ok())
                    .unwrap_or(Value::Null);
                let names: Vec<&str> = e
                    .get("participants")
                    .and_then(Value::as_array)
                    .map(|p| p.iter().filter_map(|p| p.get("name").and_then(Value::as_str)).collect())
                    .unwrap_or_default();
                json!({
                    "id": id,
                    "started": e.get("started"),
                    "ended": e.get("ended"),
                    "seconds": (ticks as f64 / hz * 10.0).round() / 10.0,
                    "participants": names,
                    "about": about,
                    "chronicle": chronicle_path(&args.run, id).exists(),
                })
            })
            .collect();
        return Ok(json!({ "ok": true, "run": args.run.display().to_string(), "episodes": rows }));
    };
    let chronicler = G::chronicler().ok_or_else(|| format!("{} has no chronicler", G::NAME))?;
    let episode = episodes.iter().find(|e| e.get("id").and_then(Value::as_u64) == Some(id)).cloned();
    let path = chronicle_path(&args.run, id);
    let (source, lines) = if path.exists() && !args.replay && args.from.is_none() && args.to.is_none() {
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let lines = text
            .lines()
            .map(|l| serde_json::from_str(l).map_err(|e| format!("{}: {e}", path.display())))
            .collect::<Result<Vec<Value>, String>>()?;
        (json!(path.display().to_string()), lines)
    } else {
        let (from, to, lines) = replay::<G>(&args, id, episode.as_ref())?;
        (json!({ "replayed": { "from": from, "to": to } }), lines)
    };
    if lines.is_empty() {
        return Err(format!("episode {id}: nothing happened in it over the ticks read (see --from/--to)"));
    }
    let mut out = json!({
        "ok": true,
        "run": args.run.display().to_string(),
        "episode": episode,
        "chronicle": source,
        "lines": lines.len(),
        "summary": chronicler.summarize(&lines),
    });
    if args.events {
        out["events"] = Value::Array(lines);
    }
    Ok(out)
}

/// Episode `id`'s chronicle, made again from the recording: the ticks replayed and its lines.
fn replay<G: Observed>(args: &EpisodeArgs, id: u64, episode: Option<&Value>) -> Result<(u64, u64, Vec<Value>), String> {
    let mut chronicler = G::chronicler().ok_or_else(|| format!("{} has no chronicler", G::NAME))?;
    let run = Run::<G>::open(&args.run).map_err(|e| e.to_string())?;
    let (start, end) = (run.start_tick(), run.end_tick());
    let tick_of = |key: &str| episode.and_then(|e| e.get(key)).and_then(Value::as_u64);
    let from = args.from.or_else(|| tick_of("started").map(|t| t.saturating_sub(1))).unwrap_or(start).clamp(start, end);
    let to =
        args.to.or_else(|| tick_of("ended").map(|t| t.saturating_add(AFTER * G::TICK_HZ as u64))).unwrap_or(end).clamp(from, end);
    let mut partition = run.state_at(from).map_err(|e| e.to_string())?;
    let mut chronicle = Chronicle::default();
    chronicler.observe(partition.world(), &mut chronicle);
    while partition.tick() < to {
        partition.step(&run.inputs[(partition.tick() - start) as usize]);
        chronicler.observe(partition.world(), &mut chronicle);
    }
    let lines = chronicle
        .take(id)
        .iter()
        .map(|l| serde_json::from_str(l).map_err(|e| format!("a chronicle line is not JSON: {e}")))
        .collect::<Result<Vec<Value>, String>>()?;
    Ok((from, to, lines))
}
