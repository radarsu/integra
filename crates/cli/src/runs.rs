//! Offline commands: simulate, replay, inspect, why, fork, audit, schema.

use std::path::{Path, PathBuf};
use std::time::Instant;

use integra_kernel::Epoch;
use integra_host::costs::{Costs, Span, table as cost_table};
use integra_host::{Authority, Recorder, Run, Store, continue_with_bots};
use integra_kernel::{EntityId, Filter, Game, Hosting, Observed, Partition, StepCosts, Toolkit, WriteAudit, Written};
use serde_json::{Value, json};

use crate::edit::apply_set;

/// Where `integra sim` starts.
pub enum Start {
    /// Tick 0 of a level, or of the game's default world.
    Fresh { level: Option<String> },
    /// A stored world, as a server left it: a copy to experiment on, never written back. A
    /// directory (`worlds/realm`) or a store URL (`s3://bucket/prefix/realm`); its last
    /// segment is the partition's name.
    Stored(String),
}

/// A stored world's newest complete save, under any epoch, loaded with this build; `Err` if
/// there is none.
fn load_stored<G: Hosting>(spec: &str) -> Result<(Partition<G>, Value), String> {
    let (backend, name) = integra_objects::open_partition(spec).map_err(|e| e.to_string())?;
    let store = Store::new(backend, &name, Epoch(u64::MAX));
    let (_, meta) =
        store.newest().map_err(|e| e.to_string())?.ok_or_else(|| format!("{spec} holds no stored world"))?;
    let loaded = store
        .load::<G>(meta.level.as_deref(), |_, _| {})
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{spec} holds no stored world"))?;
    let report = json!({
        "store": spec,
        "level": meta.level,
        "epoch": loaded.epoch.0,
        "snapshot_tick": meta.tick,
        "replayed": loaded.replayed,
        "diverged": loaded.diverged.map(|d| d.to_string()),
        "tick": loaded.partition.tick(),
        "restored": loaded.restored,
    });
    Ok((loaded.partition, report))
}

/// Whether `spec` is a stored world (rather than a recording's directory): a URL, or a
/// directory of epochs rather than of a run's files.
pub(crate) fn is_stored(spec: &str) -> bool {
    if spec.contains("://") {
        return true;
    }
    let dir = Path::new(spec);
    !dir.join("manifest.json").exists()
        && std::fs::read_dir(dir).is_ok_and(|entries| {
            entries.flatten().any(|e| e.file_name().to_str().is_some_and(|n| n.parse::<u64>().is_ok()))
        })
}

pub fn sim<G: Hosting + Toolkit>(
    start: Start,
    seed: u64,
    bots: u32,
    ticks: u64,
    record: Option<PathBuf>,
) -> Result<Value, String> {
    let (partition, from) = match start {
        Start::Fresh { level } => (Partition::<G>::start(level.as_deref(), seed)?, Value::Null),
        Start::Stored(spec) => load_stored::<G>(&spec)?,
    };
    let fresh = partition.tick() == 0;
    let mut authority = Authority::new(partition);
    let mut recorder = match &record {
        Some(dir) => Some(
            Recorder::create(
                dir,
                authority.partition(),
                fresh.then_some(seed),
                integra_host::snapshot_every::<G>(),
                "integra sim",
            )
            .map_err(|e| e.to_string())?,
        ),
        None => None,
    };
    for i in 0..bots {
        authority.join_bot(seed.wrapping_add(i as u64), integra_host::Link::default());
    }
    let started = Instant::now();
    for _ in 0..ticks {
        let input = authority.step();
        if let Some(r) = recorder.as_mut() {
            r.record(&input, authority.partition()).map_err(|e| e.to_string())?;
        }
    }
    let wall = started.elapsed().as_secs_f64();
    if let Some(r) = recorder {
        r.finish(authority.partition()).map_err(|e| e.to_string())?;
    }
    let simulated = ticks as f64 / G::TICK_HZ as f64;
    Ok(json!({
        "ok": true,
        "seed": seed,
        "from": from,
        "tick": authority.partition().tick(),
        "hash": authority.partition().hash(),
        "simulated_seconds": simulated,
        "wall_seconds": wall,
        "realtime_factor": (simulated / wall.max(1e-9)).round(),
        "summary": G::summary(authority.partition().world()),
        "record": record.map(|d| d.display().to_string()),
    }))
}

pub fn replay<G: Game>(run: &Path, until: Option<u64>) -> Result<Value, String> {
    let run = Run::<G>::open(run).map_err(|e| e.to_string())?;
    let verification = run.verify(until).map_err(|e| e.to_string())?;
    serde_json::to_value(verification).map_err(|e| e.to_string())
}

/// A share of the step under which [`costs`]' text table puts a system with "the rest".
const LEAST_SHARE: f64 = 0.001;

/// What each of the game's rules costs on a recording: the run replayed from its first snapshot
/// with every step metered (`Partition::step_metered`, by this machine's clock), and the table
/// of it (`integra_host::costs`): per system and for the input's ops, µs per tick (mean, p95,
/// p99, max over every tick replayed) and its share of the step, the costliest first. With
/// `table`, printed as text for a person instead of answered as JSON. The replay is checked
/// against the hash the recording kept at its last tick (`matches_recording`; `integra replay`
/// checks every tick and says what diverged).
pub fn costs<G: Game>(run_dir: &Path, until: Option<u64>, table: bool) -> Result<Value, String> {
    let run = Run::<G>::open(run_dir).map_err(|e| e.to_string())?;
    let to_tick = until.unwrap_or(run.end_tick()).clamp(run.start_tick(), run.end_tick());
    let mut partition = run.state_at(run.start_tick()).map_err(|e| e.to_string())?;
    let mut costs = Costs::new(partition.schedule(), &[]);
    let mut step = StepCosts::default();
    let started = Instant::now();
    let mut clock = move || started.elapsed().as_nanos() as u64;
    while partition.tick() < to_tick {
        let input = &run.inputs[(partition.tick() - run.start_tick()) as usize];
        partition.step_metered(input, &mut clock, &mut step);
        costs.tick(&step, &[]);
    }
    let hash = partition.hash();
    let matches = run.hashes.iter().find(|(tick, _)| *tick == to_tick).map(|(_, recorded)| *recorded == hash);
    let ticks = costs.ticks(Span::Start);
    if table && matches != Some(false) {
        println!(
            "{}: {} ticks {}..{} of {}, {:.1} µs a step; per system, µs per tick",
            run_dir.display(),
            ticks,
            run.start_tick(),
            to_tick,
            G::NAME,
            costs.spent(Span::Start) as f64 / 1e3 / ticks.max(1) as f64
        );
        print!("{}", cost_table(&costs.lines(Span::Start), ticks, LEAST_SHARE));
        return Ok(Value::Null);
    }
    let report = costs.report(Span::Start, costs.spent(Span::Start), false);
    Ok(json!({
        "ok": matches != Some(false),
        "run": run_dir.display().to_string(),
        "from_tick": run.start_tick(),
        "to_tick": to_tick,
        "final_hash": hash,
        "matches_recording": matches,
        "ticks": ticks,
        "step_us": report["tick_us"],
        "parts": report["parts"],
    }))
}

/// One rule's writes over a replay ([`writes`]): its name, how many of them changed nothing, and
/// each column it stamped.
type RuleWrites<'a> = (&'a str, u64, Vec<(&'a str, Written)>);

/// Which columns each of the game's rules writes on a recording, and how often for nothing: the
/// run replayed from its first snapshot (`Partition::step_watched`), each column's stamp and
/// digest compared before and after every rule (`WriteAudit`). Per rule (and for the input's
/// ops), per column it stamped: on how many ticks (`stamped`), on how many of those the column's
/// bytes were different afterwards (`changed`), and the rest (`idle`: writes that changed
/// nothing, each of which costs the state hash, the views and every memo keyed by the column's
/// stamp a column worked out again). The most idle first. With `table`, printed as text for a
/// person. Checked against the recording as [`costs`] is.
pub fn writes<G: Game>(run_dir: &Path, until: Option<u64>, table: bool) -> Result<Value, String> {
    let run = Run::<G>::open(run_dir).map_err(|e| e.to_string())?;
    let to_tick = until.unwrap_or(run.end_tick()).clamp(run.start_tick(), run.end_tick());
    let mut partition = run.state_at(run.start_tick()).map_err(|e| e.to_string())?;
    let columns: Vec<&'static str> = partition.world().schema().components().iter().map(|c| c.name).collect();
    // The rules, as the audit numbers them: the ops first, then the schedule's systems in order.
    let mut names = vec![integra_host::costs::OPS];
    names.extend(partition.schedule().systems().iter().map(|s| s.name));
    let mut audit = WriteAudit::new();
    audit.take(partition.world());
    while partition.tick() < to_tick {
        let input = &run.inputs[(partition.tick() - run.start_tick()) as usize];
        partition.step_watched(input, &mut |system, world| audit.seen(system.map_or(0, |s| s + 1), world));
    }
    let hash = partition.hash();
    let matches = run.hashes.iter().find(|(tick, _)| *tick == to_tick).map(|(_, recorded)| *recorded == hash);
    let ticks = to_tick - run.start_tick();
    // Each rule's columns, the most idle first; the rules by how many idle writes they made.
    let mut rules: Vec<RuleWrites<'_>> = Vec::new();
    for (rule, column, w) in audit.written() {
        if rules.last().is_none_or(|(name, _, _)| *name != names[rule]) {
            rules.push((names[rule], 0, Vec::new()));
        }
        let (_, idle, row) = rules.last_mut().expect("pushed");
        *idle += w.idle();
        row.push((columns[column], w));
    }
    for (_, _, row) in &mut rules {
        row.sort_by_key(|(column, w)| (std::cmp::Reverse(w.idle()), std::cmp::Reverse(w.stamped), *column));
    }
    rules.sort_by_key(|(name, idle, _)| (std::cmp::Reverse(*idle), *name));
    if table && matches != Some(false) {
        println!(
            "{}: {} ticks {}..{} of {}; per rule, the columns it wrote: ticks stamped, ticks changed, idle",
            run_dir.display(),
            ticks,
            run.start_tick(),
            to_tick,
            G::NAME
        );
        let wide = |of: &mut dyn Iterator<Item = &str>| of.map(str::len).max().unwrap_or(0);
        let rule_wide = wide(&mut rules.iter().map(|(name, _, _)| *name));
        let column_wide = wide(&mut rules.iter().flat_map(|(_, _, row)| row.iter().map(|(column, _)| *column)));
        for (name, _, row) in &rules {
            for (at, (column, w)) in row.iter().enumerate() {
                let name = if at == 0 { name } else { "" };
                println!(
                    "{name:rule_wide$}  {column:column_wide$}  {:>8}  {:>8}  {:>8}",
                    w.stamped,
                    w.changed,
                    w.stamped - w.changed
                );
            }
        }
        return Ok(Value::Null);
    }
    let rules: Vec<Value> = rules
        .iter()
        .map(|(name, idle, row)| {
            let columns: Vec<Value> = row
                .iter()
                .map(|(column, w)| json!({ "column": column, "stamped": w.stamped, "changed": w.changed, "idle": w.stamped - w.changed }))
                .collect();
            json!({ "name": name, "kind": if *name == integra_host::costs::OPS { "part" } else { "rule" }, "idle": idle, "columns": columns })
        })
        .collect();
    Ok(json!({
        "ok": matches != Some(false),
        "run": run_dir.display().to_string(),
        "from_tick": run.start_tick(),
        "to_tick": to_tick,
        "final_hash": hash,
        "matches_recording": matches,
        "ticks": ticks,
        "rules": rules,
    }))
}

/// Replay a recording through the game's anti-cheat auditor (`Observed::auditor`). Where the server
/// logged which account played which actor (`accounts.jsonl` in the run), the report names them.
pub fn audit<G: Observed>(run_dir: &Path) -> Result<Value, String> {
    let Some(mut auditor) = G::auditor() else {
        return Err(format!("{} has no auditor", G::NAME));
    };
    let run = Run::<G>::open(run_dir).map_err(|e| e.to_string())?;
    let mut partition = run.state_at(run.start_tick()).map_err(|e| e.to_string())?;
    for input in &run.inputs {
        auditor.observe(partition.world(), input);
        partition.step(input);
    }
    let mut report = auditor.report();
    let accounts = account_log(run_dir);
    if let Some(actors) = report.get_mut("actors").and_then(Value::as_array_mut) {
        for entry in actors {
            if let Some(name) = entry.get("actor").and_then(|a| accounts.get(&a.to_string())) {
                entry["account"] = json!(name);
            }
        }
    }
    Ok(json!({
        "ok": true,
        "run": run_dir.display().to_string(),
        "from_tick": run.start_tick(),
        "to_tick": run.end_tick(),
        "audit": report,
    }))
}

/// `actor → account name` from a server recording's `accounts.jsonl` (one `{"actor", "account"}`
/// object per line); empty if there is none (bots, `integra sim`).
fn account_log(run_dir: &Path) -> std::collections::BTreeMap<String, String> {
    std::fs::read_to_string(run_dir.join("accounts.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|v| Some((v.get("actor")?.to_string(), v.get("account")?.as_str()?.to_string())))
        .collect()
}

pub fn inspect<G: Hosting>(
    run: &str,
    tick: Option<u64>,
    components: Vec<String>,
    entities: Vec<u64>,
) -> Result<Value, String> {
    let filter = Filter { components, entities: entities.into_iter().map(EntityId).collect() };
    if is_stored(run) {
        if tick.is_some() {
            return Err("a stored world is at one tick: `--tick` is for recordings".into());
        }
        return Ok(load_stored::<G>(run)?.0.inspect(&filter));
    }
    let run = Run::<G>::open(Path::new(run)).map_err(|e| e.to_string())?;
    let partition = run.state_at(tick.unwrap_or(run.end_tick())).map_err(|e| e.to_string())?;
    Ok(partition.inspect(&filter))
}

/// `integra why`: what the rules said about an entity at a moment of a recording, replayed with
/// their notes heard ([`Run::why`]).
pub fn why<G: Game>(run: &Path, ask: &integra_host::why::Ask) -> Result<Value, String> {
    let run = Run::<G>::open(run).map_err(|e| e.to_string())?;
    serde_json::to_value(run.why(ask).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

pub fn fork<G: Toolkit>(
    run: &Path,
    tick: u64,
    ticks: u64,
    seed: u64,
    sets: &[String],
    record: Option<PathBuf>,
) -> Result<Value, String> {
    let source = Run::<G>::open(run).map_err(|e| e.to_string())?;
    let mut fork = source.state_at(tick).map_err(|e| e.to_string())?;
    for edit in sets {
        apply_set(fork.world_mut(), edit)?;
    }
    let mut recorder = match &record {
        Some(dir) => {
            let note = format!("fork of {} at tick {tick}, edits: {sets:?}", run.display());
            Some(
                Recorder::create(dir, &fork, None, integra_host::snapshot_every::<G>(), &note)
                    .map_err(|e| e.to_string())?,
            )
        }
        None => None,
    };
    continue_with_bots(&mut fork, seed, ticks, recorder.as_mut()).map_err(|e| e.to_string())?;
    if let Some(r) = recorder {
        r.finish(&fork).map_err(|e| e.to_string())?;
    }
    // The recording at the same tick, for comparison (only while the recording reaches it).
    let original = if fork.tick() <= source.end_tick() {
        let at = source.state_at(fork.tick()).map_err(|e| e.to_string())?;
        json!({ "tick": at.tick(), "hash": at.hash(), "summary": G::summary(at.world()) })
    } else {
        json!(null)
    };
    Ok(json!({
        "ok": true,
        "from": { "run": run.display().to_string(), "tick": tick },
        "edits": sets,
        "fork": { "tick": fork.tick(), "hash": fork.hash(), "summary": G::summary(fork.world()) },
        "original": original,
        "record": record.map(|d| d.display().to_string()),
    }))
}

pub fn schema<G: Toolkit>() -> Value {
    let schema = G::schema();
    json!({
        "game": G::NAME,
        "tick_hz": G::TICK_HZ,
        "fingerprint": format!("{:016x}", schema.fingerprint()),
        "components": schema.describe(),
        "tables": schema.describe_tables(),
        "asks": schema.describe_asks(),
        "systems": G::schedule().systems().iter().map(|s| s.name).collect::<Vec<_>>(),
        "command": G::describe_command(),
        "levels": G::levels(),
        "tools": integra_kernel::tool::describe(&G::tools())["tools"],
    })
}

#[cfg(test)]
mod tests {
    use integra_kernel::{ActorCommand, ActorId, Bot, Component, Random, Schedule, Schema, TickInput, World};

    use super::*;

    fn draw(world: &mut World, _: &TickInput<u32>) {
        world.resource_mut::<Random>().next_u64();
    }

    /// Every fourth tick's worth of work, so that its cost shows.
    fn churn(world: &mut World, input: &TickInput<u32>) {
        for _ in 0..(input.tick % 4) * 2000 {
            world.resource_mut::<Random>().next_u64();
        }
    }

    /// A game of two rules whose costs differ, for `costs` to tell apart (`integra_toy` costs too
    /// little to measure).
    struct Costed;

    impl Game for Costed {
        type Command = u32;
        const NAME: &'static str = "costed";
        const TICK_HZ: u32 = 20;

        fn schema() -> Schema {
            Schema::builder().build()
        }
        fn schedule() -> Schedule<u32> {
            Schedule::new().add("draw", draw).add("churn", churn)
        }
        fn init(world: &mut World, seed: u64) {
            world.insert_resource(Random::seeded(seed));
        }
        fn last_commands(_: &World) -> Vec<ActorCommand<u32>> {
            Vec::new()
        }
        fn bot(_: ActorId, _: u64) -> Box<dyn Bot<u32>> {
            unimplemented!()
        }
    }

    #[test]
    fn a_recording_replayed_says_what_each_system_cost() {
        let dir = std::env::temp_dir().join(format!("integra-cli-costs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut partition = Partition::<Costed>::new(3);
        let mut recorder = Recorder::create(&dir, &partition, Some(3), 16, "a test").expect("a run");
        for _ in 0..40 {
            let input = TickInput::new(partition.tick());
            partition.step(&input);
            recorder.record(&input, &partition).expect("recorded");
        }
        recorder.finish(&partition).expect("finished");

        let report = costs::<Costed>(&dir, None, false).expect("costed");
        assert_eq!(report["ok"], true, "{report}");
        assert_eq!(report["matches_recording"], true, "metering changes nothing: {report}");
        assert_eq!(report["final_hash"], json!(partition.hash()));
        assert_eq!((report["from_tick"].as_u64(), report["to_tick"].as_u64(), report["ticks"].as_u64()), (Some(0), Some(40), Some(40)));
        assert_eq!(report["step_us"]["n"], 40);
        let parts = report["parts"].as_array().expect("its lines");
        let names: Vec<&str> = parts.iter().map(|p| p["name"].as_str().expect("a name")).collect();
        assert_eq!(names, ["churn", "draw"], "every system, the costliest first: {report}");
        for part in parts {
            assert_eq!((&part["kind"], &part["ran"]), (&json!("rule"), &json!(40)), "{part}");
            assert!(part["max_us"].as_f64() >= part["p95_us"].as_f64(), "{part}");
        }
        let shares: f64 = parts.iter().map(|p| p["share"].as_f64().expect("a share")).sum();
        assert!((shares - 1.0).abs() < 0.01, "the systems are the step: {report}");
        // The same replay as `integra replay` checks, hash by hash.
        assert_eq!(replay::<Costed>(&dir, None).expect("replayed")["ok"], true);

        // Up to a tick: that many ticks, and the hash the recording kept there.
        let report = costs::<Costed>(&dir, Some(10), false).expect("costed");
        assert_eq!((report["ticks"].as_u64(), report["matches_recording"].as_bool()), (Some(10), Some(true)));
        // As a table for a person: printed, nothing more answered.
        assert_eq!(costs::<Costed>(&dir, None, true), Ok(Value::Null));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Takes the world's random numbers to write each tick, and draws one every fourth.
    fn count(world: &mut World, input: &TickInput<u32>) {
        let random = world.resource_mut::<Random>();
        if input.tick % 4 == 0 {
            random.next_u64();
        }
    }

    /// Reads, and writes nothing.
    fn look(world: &mut World, _: &TickInput<u32>) {
        let _ = world.resource::<Random>();
    }

    /// A game of a rule that only reads, one that draws a number every tick and one that takes the
    /// numbers every tick but draws only every fourth, for `writes` to tell apart.
    struct Counted;

    impl Game for Counted {
        type Command = u32;
        const NAME: &'static str = "counted";
        const TICK_HZ: u32 = 20;

        fn schema() -> Schema {
            Schema::builder().build()
        }
        fn schedule() -> Schedule<u32> {
            Schedule::new().add("look", look).add("draw", draw).add("count", count)
        }
        fn init(world: &mut World, seed: u64) {
            world.insert_resource(Random::seeded(seed));
        }
        fn last_commands(_: &World) -> Vec<ActorCommand<u32>> {
            Vec::new()
        }
        fn bot(_: ActorId, _: u64) -> Box<dyn Bot<u32>> {
            unimplemented!()
        }
    }

    #[test]
    fn a_recording_replayed_says_which_columns_each_rule_wrote_for_nothing() {
        let dir = std::env::temp_dir().join(format!("integra-cli-writes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut partition = Partition::<Counted>::new(3);
        let mut recorder = Recorder::create(&dir, &partition, Some(3), 16, "a test").expect("a run");
        for _ in 0..40 {
            let input = TickInput::new(partition.tick());
            partition.step(&input);
            recorder.record(&input, &partition).expect("recorded");
        }
        recorder.finish(&partition).expect("finished");

        let report = writes::<Counted>(&dir, None, false).expect("watched");
        assert_eq!(report["ok"], true, "{report}");
        assert_eq!(report["matches_recording"], true, "watching changes nothing: {report}");
        assert_eq!(report["final_hash"], json!(partition.hash()));
        assert_eq!(report["ticks"], 40);
        let rules = report["rules"].as_array().expect("its rules");
        let names: Vec<&str> = rules.iter().map(|r| r["name"].as_str().expect("a name")).collect();
        assert_eq!(names, ["count", "draw"], "the most idle first, one that wrote nothing left out: {report}");
        let columns = |rule: &Value| -> Vec<(String, u64, u64, u64)> {
            let number = |c: &Value, of: &str| c[of].as_u64().expect("a count");
            rule["columns"]
                .as_array()
                .expect("its columns")
                .iter()
                .map(|c| {
                    let name = c["column"].as_str().expect("a name").to_string();
                    (name, number(c, "stamped"), number(c, "changed"), number(c, "idle"))
                })
                .collect()
        };
        assert_eq!(columns(&rules[0]), [(Random::NAME.to_string(), 40, 10, 30)], "{report}");
        assert_eq!(rules[0]["idle"], 30);
        assert_eq!(columns(&rules[1]), [(Random::NAME.to_string(), 40, 40, 0)], "a draw is another number: {report}");

        let report = writes::<Counted>(&dir, Some(10), false).expect("watched");
        assert_eq!((report["ticks"].as_u64(), report["matches_recording"].as_bool()), (Some(10), Some(true)));
        assert_eq!(writes::<Counted>(&dir, None, true), Ok(Value::Null));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `--until` before a recording's first tick replays nothing of it, and says so.
    #[test]
    fn what_ends_before_a_recording_begins_is_nothing() {
        let dir = std::env::temp_dir().join(format!("integra-cli-early-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut partition = Partition::<Costed>::new(3);
        for _ in 0..5 {
            partition.step(&TickInput::new(partition.tick()));
        }
        let mut recorder = Recorder::create(&dir, &partition, Some(3), 16, "a test").expect("a run");
        for _ in 0..10 {
            let input = TickInput::new(partition.tick());
            partition.step(&input);
            recorder.record(&input, &partition).expect("recorded");
        }
        recorder.finish(&partition).expect("finished");
        for report in [writes::<Costed>(&dir, Some(2), false), costs::<Costed>(&dir, Some(2), false)] {
            let report = report.expect("replayed");
            assert_eq!((report["to_tick"].as_u64(), report["ticks"].as_u64()), (Some(5), Some(0)), "{report}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
