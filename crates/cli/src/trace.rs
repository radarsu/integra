//! `integra trace`: how values change over a span of time, in a recording or a client's flight
//! log, so following one entity tick by tick never needs a throwaway probe program.
//!
//! A trace is a set of series (one per entity or actor, component and field) sampled on one
//! axis: the recording's ticks, or the flight log's frames. Agents read the output in a context
//! window, so the default is small: per series a summary (first and last value, how often it
//! changed, ranges and the biggest step for numbers and vectors) and at most `--limit` points.
//! `--changes` lists only where values changed, `--jump DIST` only the steps longer than DIST
//! (teleports, snaps, corrections), and `--out` writes every sample to a file for anything else.
//!
//! A recording is stepped from the nearest snapshot exactly as [`Run::state_at`] does, and only
//! the selected components are read as JSON (the serializer `inspect` uses), so minutes of a
//! session trace in seconds.

mod path;
mod series;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use integra_host::Run;
use integra_kernel::{ActorId, EntityId, Game};
use serde_json::{Map, Value, json};

use path::FieldPath;
use series::{Axis, Sample, Series};

#[derive(clap::Args)]
pub struct TraceArgs {
    /// A recording directory (as `replay` and `inspect` take) or a client flight log
    /// (`*.flight.jsonl`).
    pub source: PathBuf,
    /// First tick (recordings) or frame (flight logs) to trace; default: the start.
    #[arg(long)]
    pub from: Option<u64>,
    /// Last tick or frame to trace; default: the end.
    #[arg(long)]
    pub to: Option<u64>,
    /// Flight logs: first frame at or after this many milliseconds since the client started.
    #[arg(long)]
    pub from_ms: Option<f64>,
    /// Flight logs: last frame at or before this many milliseconds.
    #[arg(long)]
    pub to_ms: Option<f64>,
    /// Recordings: an entity to follow (repeatable).
    #[arg(long = "entity")]
    pub entities: Vec<u64>,
    /// Recordings: an actor to follow (repeatable), through whichever entity it controls at each
    /// tick (`Game::actor_entity`).
    #[arg(long = "actor")]
    pub actors: Vec<u32>,
    /// Recordings: a component to read (repeatable), e.g. game.Body. Without --entity or
    /// --actor, every entity that has it is traced.
    #[arg(long = "component")]
    pub components: Vec<String>,
    /// A path into the value (repeatable): into each component for recordings (`pos`, `pos.y`),
    /// into each frame for flight logs (`own.drawn`, `others[entity=9].drawn`, `events[0].kind`).
    #[arg(long = "field")]
    pub fields: Vec<String>,
    /// Sample every N ticks or frames.
    #[arg(long, default_value_t = 1)]
    pub every: u64,
    /// At most this many points (or changes, or jumps) per series on stdout.
    #[arg(long, default_value_t = 60)]
    pub limit: usize,
    /// Instead of points: the runs of equal value (value, from, to).
    #[arg(long)]
    pub changes: bool,
    /// Instead of points: only steps between consecutive samples longer than DIST (vectors:
    /// Euclidean distance; numbers: absolute difference). Series without one are left out.
    #[arg(long, value_name = "DIST")]
    pub jump: Option<f64>,
    /// Write every sample of every series to FILE (`.jsonl` or `.csv`); stdout keeps the summary.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Decimal places of numbers shown on stdout (--out keeps them whole).
    #[arg(long, default_value_t = 3)]
    pub digits: u32,
    /// At most this many series on stdout.
    #[arg(long, default_value_t = 24)]
    pub max_series: usize,
}

/// Who a recording series follows.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    Actor(u32),
    Entity(u64),
}

/// One series: who, what and where, as shown and as a one-line label.
struct Traced {
    about: Map<String, Value>,
    label: String,
    series: Series,
}

struct Trace {
    source: Value,
    axis: Axis,
    series: Vec<Traced>,
}

pub fn run<G: Game>(args: TraceArgs) -> Result<Value, String> {
    if args.every == 0 {
        return Err("--every must be at least 1".into());
    }
    let fields = args.fields.iter().map(|f| FieldPath::parse(f)).collect::<Result<Vec<_>, _>>()?;
    let trace = if args.source.is_file() {
        flight(&args, &fields)?
    } else if crate::runs::is_stored(&args.source.to_string_lossy()) {
        let dir = args.source.display();
        return Err(format!(
            "{dir} is a stored world: one moment, nothing to trace over time. `integra inspect {dir}` shows it; \
             `integra sim --from {dir} --record <run>` makes a recording to trace"
        ));
    } else {
        recording::<G>(&args, &fields)?
    };
    if let Some(out) = &args.out {
        write_out(&trace, out)?;
    }
    let report = report(&trace, &args);
    let mut text = String::new();
    compact(&report, 0, &mut text);
    println!("{text}");
    Ok(Value::Null)
}

fn recording<G: Game>(args: &TraceArgs, fields: &[FieldPath]) -> Result<Trace, String> {
    if args.from_ms.is_some() || args.to_ms.is_some() {
        return Err("--from-ms/--to-ms are for flight logs; a recording takes --from/--to in ticks".into());
    }
    let run = Run::<G>::open(&args.source).map_err(|e| e.to_string())?;
    let (start, end) = (run.start_tick(), run.end_tick());
    let from = args.from.unwrap_or(start);
    let to = args.to.unwrap_or(end);
    if from < start || to > end || from > to {
        return Err(format!("--from {from} --to {to}: this run holds ticks {start}..={end}"));
    }
    let schema = G::schema();
    let mut components = Vec::new();
    for name in &args.components {
        let index = schema
            .index_of_name(name)
            .ok_or_else(|| format!("no component `{name}` in {} (see `integra schema`)", G::NAME))?;
        components.push((index, name.clone()));
    }
    let explicit: Vec<Target> =
        args.actors.iter().map(|&a| Target::Actor(a)).chain(args.entities.iter().map(|&e| Target::Entity(e))).collect();
    if explicit.is_empty() && components.is_empty() {
        return Err("say what to trace: --entity or --actor, and/or --component (then every entity that has it)".into());
    }
    let every_component = components.is_empty();
    if every_component {
        components = schema.components().iter().enumerate().map(|(i, c)| (i, c.name.to_string())).collect();
    }
    let field_choices: Vec<Option<&FieldPath>> =
        if fields.is_empty() { vec![None] } else { fields.iter().map(Some).collect() };

    // Series by (target, component, field), in that order.
    let mut series: BTreeMap<(Target, usize, usize), Series> = BTreeMap::new();
    let mut actor_entities: BTreeMap<u32, BTreeSet<u64>> = BTreeMap::new();
    let mut samples = Vec::new();
    let mut partition = run.state_at(from).map_err(|e| e.to_string())?;
    loop {
        let tick = partition.tick();
        if (tick - from).is_multiple_of(args.every) || tick == to {
            let i = samples.len();
            samples.push(Sample { at: tick, t_ms: None, tick: None });
            let world = partition.world();
            let mut visit = |target: Target, id: Option<EntityId>, must: bool| {
                for (c, (index, _)) in components.iter().enumerate() {
                    let value = id.and_then(|id| world.json_at(id, *index));
                    if value.is_none() && !must {
                        continue;
                    }
                    for (f, field) in field_choices.iter().enumerate() {
                        let v = match (field, &value) {
                            (Some(path), Some(v)) => path.get(v).cloned(),
                            (None, v) => v.clone(),
                            (_, None) => None,
                        };
                        series.entry((target, c, f)).or_insert_with(|| Series::starting_at(i)).push(v);
                    }
                }
            };
            if explicit.is_empty() {
                for id in world.entities() {
                    visit(Target::Entity(id.0), Some(id), false);
                }
            }
            for &target in &explicit {
                let id = match target {
                    Target::Entity(e) => Some(EntityId(e)).filter(|&id| world.contains(id)),
                    Target::Actor(a) => {
                        let id = G::actor_entity(world, ActorId(a));
                        if let Some(id) = id {
                            actor_entities.entry(a).or_default().insert(id.0);
                        }
                        id
                    }
                };
                visit(target, id, !every_component);
            }
            for s in series.values_mut() {
                if s.len() == i {
                    s.push(None);
                }
            }
        }
        if tick >= to {
            break;
        }
        partition.step(&run.inputs[(tick - start) as usize]);
    }

    let series = series
        .into_iter()
        .map(|((target, c, f), series)| {
            let mut about = Map::new();
            let who = match target {
                Target::Entity(0) => {
                    about.insert("entity".into(), json!("world"));
                    "world".to_string()
                }
                Target::Entity(e) => {
                    about.insert("entity".into(), json!(e));
                    format!("entity {e}")
                }
                Target::Actor(a) => {
                    about.insert("actor".into(), json!(a));
                    about.insert("entities".into(), json!(actor_entities.get(&a).cloned().unwrap_or_default()));
                    format!("actor {a}")
                }
            };
            let component = &components[c].1;
            about.insert("component".into(), json!(component));
            let mut label = format!("{who} {component}");
            if let Some(field) = field_choices[f] {
                about.insert("field".into(), json!(field.text()));
                label = format!("{label}.{}", field.text());
            }
            Traced { about, label, series }
        })
        .collect();
    let source = json!({
        "run": args.source.display().to_string(),
        "game": run.manifest.game,
        "commit": run.manifest.commit,
        "ticks": [start, end],
        "tick_hz": run.manifest.tick_hz,
    });
    Ok(Trace { source, axis: Axis { unit: "tick", samples }, series })
}

/// A client flight log: a header line (`"flight": 1`), then one JSON object per frame with at
/// least `frame`, `t_ms` and `tick`; everything else is read as generic JSON through `--field`.
fn flight(args: &TraceArgs, fields: &[FieldPath]) -> Result<Trace, String> {
    if !args.entities.is_empty() || !args.actors.is_empty() || !args.components.is_empty() {
        return Err("a flight log has no components: select with --field into each frame, e.g. --field own.drawn \
                    or --field 'others[entity=9].drawn'"
            .into());
    }
    let name = args.source.display().to_string();
    let file = std::fs::File::open(&args.source).map_err(|e| format!("{name}: {e}"))?;
    let mut lines = BufReader::new(file).lines();
    let header: Value = lines
        .next()
        .ok_or_else(|| format!("{name} is empty"))?
        .map_err(|e| format!("{name}: {e}"))
        .and_then(|l| serde_json::from_str(&l).map_err(|e| format!("{name}: line 1: {e}")))?;
    if header.get("flight").is_none() {
        return Err(format!(
            "{name} is not a flight log (its first line has no \"flight\"), nor a recording directory"
        ));
    }
    let mut samples = Vec::new();
    let mut series: Vec<Series> = fields.iter().map(|_| Series::default()).collect();
    let mut first_keys = None;
    let mut taken = 0u64;
    for (n, line) in lines.enumerate() {
        let line = line.map_err(|e| format!("{name}: {e}"))?;
        if line.trim().is_empty() {
            continue;
        }
        let frame: Value = serde_json::from_str(&line).map_err(|e| format!("{name}: line {}: {e}", n + 2))?;
        let at =
            frame.get("frame").and_then(Value::as_u64).ok_or_else(|| format!("{name}: line {}: no frame", n + 2))?;
        let t_ms = frame.get("t_ms").and_then(Value::as_f64);
        if first_keys.is_none() {
            first_keys = frame.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>());
            if fields.is_empty() {
                break;
            }
        }
        let outside = args.from.is_some_and(|f| at < f)
            || args.to.is_some_and(|t| at > t)
            || args.from_ms.is_some_and(|f| t_ms.is_none_or(|t| t < f))
            || args.to_ms.is_some_and(|f| t_ms.is_none_or(|t| t > f));
        if outside {
            continue;
        }
        taken += 1;
        if !(taken - 1).is_multiple_of(args.every) {
            continue;
        }
        samples.push(Sample { at, t_ms, tick: frame.get("tick").and_then(Value::as_u64) });
        for (s, field) in series.iter_mut().zip(fields) {
            s.push(field.get(&frame).cloned());
        }
    }
    if fields.is_empty() {
        return Err(format!(
            "say what to trace with --field (a path into each frame); frames of {name} have: {}",
            first_keys.unwrap_or_default().join(", ")
        ));
    }
    let series = fields
        .iter()
        .zip(series)
        .map(|(field, series)| {
            let mut about = Map::new();
            about.insert("field".into(), json!(field.text()));
            Traced { about, label: field.text().to_string(), series }
        })
        .collect();
    Ok(Trace { source: json!({ "flight": name, "header": header }), axis: Axis { unit: "frame", samples }, series })
}

/// What is printed: the source, the span and each series in the shape the flags ask for.
fn report(trace: &Trace, args: &TraceArgs) -> Value {
    let scale = 10f64.powi(args.digits.min(12) as i32);
    let show = move |v: &Value| round(v, scale);
    let axis = &trace.axis;
    let mut out = Map::new();
    out.insert("ok".into(), json!(true));
    out.insert("source".into(), trace.source.clone());
    out.insert("unit".into(), json!(axis.unit));
    out.insert("from".into(), json!(axis.samples.first().map(|s| s.at)));
    out.insert("to".into(), json!(axis.samples.last().map(|s| s.at)));
    out.insert("samples".into(), json!(axis.samples.len()));
    if args.every > 1 {
        out.insert("every".into(), json!(args.every));
    }
    let capped = |mut list: Vec<Value>, key: &str, entry: &mut Map<String, Value>| {
        let total = list.len();
        list.truncate(args.limit);
        entry.insert(key.into(), json!(list));
        if total > args.limit {
            entry.insert(format!("more_{key}"), json!(total - args.limit));
        }
    };
    let mut shown = Vec::new();
    let mut jumps_total = 0;
    for traced in &trace.series {
        let mut entry = traced.about.clone();
        entry.insert("summary".into(), traced.series.summary(axis, &show));
        if let Some(threshold) = args.jump {
            let jumps = traced.series.jumps(axis, threshold, &show);
            if jumps.is_empty() {
                continue;
            }
            jumps_total += jumps.len();
            capped(jumps, "jumps", &mut entry);
        }
        if args.changes {
            capped(traced.series.changes(axis, &show), "changes", &mut entry);
        }
        if args.jump.is_none() && !args.changes {
            entry.insert("points".into(), json!(traced.series.points(axis, args.limit, &show)));
        }
        shown.push(Value::Object(entry));
    }
    out.insert("series_traced".into(), json!(trace.series.len()));
    if let Some(threshold) = args.jump {
        out.insert("jump".into(), json!(threshold));
        out.insert("jumps".into(), json!(jumps_total));
    }
    if shown.len() > args.max_series {
        out.insert(
            "more_series".into(),
            json!(format!(
                "{} more series not shown: narrow with --entity/--actor/--field, raise --max-series, or use --out",
                shown.len() - args.max_series
            )),
        );
        shown.truncate(args.max_series);
    }
    out.insert("series".into(), json!(shown));
    if let Some(path) = &args.out {
        out.insert("out".into(), json!(path.display().to_string()));
    }
    Value::Object(out)
}

/// Numbers rounded to `scale` (10^digits) for showing.
fn round(v: &Value, scale: f64) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => json!((n.as_f64().unwrap_or(0.0) * scale).round() / scale),
        Value::Array(items) => Value::Array(items.iter().map(|i| round(i, scale)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, i)| (k.clone(), round(i, scale))).collect()),
        other => other.clone(),
    }
}

/// Every present sample of every series, unrounded: JSONL (`{"series", "<unit>", "value"}`) or
/// CSV (`series,<unit>,value,x,y,z`, with x/y/z filled for vectors and numbers).
fn write_out(trace: &Trace, path: &Path) -> Result<(), String> {
    let csv = match path.extension().and_then(|e| e.to_str()) {
        Some("csv") => true,
        Some("jsonl") => false,
        _ => return Err(format!("--out {}: write .jsonl or .csv", path.display())),
    };
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut w = std::io::BufWriter::new(std::fs::File::create(path).map_err(fail)?);
    let unit = trace.axis.unit;
    if csv {
        writeln!(w, "series,{unit},value,x,y,z").map_err(fail)?;
    }
    for traced in &trace.series {
        for (i, sample) in trace.axis.samples.iter().enumerate() {
            let Some(value) = traced.series.value_at(i) else { continue };
            if csv {
                let xyz = series::numbers(value).unwrap_or_default();
                let cell = |k: usize| xyz.get(k).map(f64::to_string).unwrap_or_default();
                let quote = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
                writeln!(
                    w,
                    "{},{},{},{},{},{}",
                    quote(&traced.label),
                    sample.at,
                    quote(&value.to_string()),
                    cell(0),
                    cell(1),
                    cell(2)
                )
                .map_err(fail)?;
            } else {
                let mut line = Map::new();
                line.insert("series".into(), json!(traced.label));
                line.insert(unit.into(), json!(sample.at));
                line.insert("value".into(), value.clone());
                let line = Value::Object(line);
                writeln!(w, "{line}").map_err(fail)?;
            }
        }
    }
    w.flush().map_err(fail)
}

/// Pretty JSON that keeps anything short on one line, so a list of points reads as a column of
/// `[tick, value]` rather than a page per point.
fn compact(v: &Value, indent: usize, out: &mut String) {
    let flat = v.to_string();
    if indent + flat.len() <= 110 || !matches!(v, Value::Array(_) | Value::Object(_)) {
        out.push_str(&flat);
        return;
    }
    let pad = " ".repeat(indent + 2);
    let (open, close, items): (char, char, Vec<(Option<&String>, &Value)>) = match v {
        Value::Array(a) => ('[', ']', a.iter().map(|i| (None, i)).collect()),
        Value::Object(o) => ('{', '}', o.iter().map(|(k, i)| (Some(k), i)).collect()),
        _ => unreachable!("scalars are printed flat"),
    };
    out.push(open);
    for (n, (key, item)) in items.iter().enumerate() {
        out.push('\n');
        out.push_str(&pad);
        if let Some(key) = key {
            out.push_str(&Value::String((*key).clone()).to_string());
            out.push_str(": ");
        }
        compact(item, indent + 2, out);
        if n + 1 < items.len() {
            out.push(',');
        }
    }
    out.push('\n');
    out.push_str(&" ".repeat(indent));
    out.push(close);
}
