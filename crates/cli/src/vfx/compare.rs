//! `integra vfx compare`: two effects on the same stage (one camera framing both, the same ages
//! over the longer of them, the same seed), or one effect's file in the working tree against the
//! same file at a git revision (`--rev`): a sheet with A's row above B's over each backdrop, a
//! film of them side by side, and a report of both's look, what changed (B − A) and the findings
//! each has that the other has not. Each is held to its own visual target where its file declares
//! one (`super::beats`): a beat B loses that A held is among `only_b`.

use std::path::Path;
use std::process::Command;
use std::time::Instant;

use serde_json::{Value, json};

use super::beats::{self, Measured, Variants};
use super::library::Files;
use super::look::{self, Finding, Report};
use super::preview::{judged, over, section, write};
use super::shoot::{Shoot, record};
use super::stage::{self, Plan, StageArgs};
use super::{Game, finite, lint, round};
use crate::image::raster::Image;

#[derive(clap::Args)]
pub struct CompareArgs {
    /// The first effect (A, the one before), by name (`effects/<name>.json` of the library) or an
    /// effect file's path. With `--rev`: the only one.
    pub a: String,
    /// The second (B, the one after).
    #[arg(required_unless_present = "rev")]
    pub b: Option<String>,
    /// Compare the effect's file as it is in the working tree (B) against the same file at this
    /// git revision (A, `git show <rev>:<file>`): before and after of one effect.
    #[arg(long, conflicts_with = "b")]
    pub rev: Option<String>,
    /// Hold B (the one after) to the bar: fail (exit non-zero, `ok` false) if any `warn` finding
    /// of B's stands, static or measured, or anything of B's is over its budget at a quality drawn
    /// (default: succeed whatever is found).
    #[arg(long)]
    pub strict: bool,
    #[command(flatten)]
    pub stage: StageArgs,
}

/// `path` as it was at the git revision `rev`.
fn at_revision(path: &Path, rev: &str) -> Result<Vec<u8>, String> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let file = path.file_name().and_then(|f| f.to_str()).ok_or("an effect file's name")?;
    let shown = Command::new("git").arg("-C").arg(dir).arg("show").arg(format!("{rev}:./{file}")).output().map_err(|e| format!("git: {e}"))?;
    if !shown.status.success() {
        return Err(format!("git show {rev}:./{file} (in {}): {}", dir.display(), String::from_utf8_lossy(&shown.stderr).trim()));
    }
    Ok(shown.stdout)
}

/// B − A of every number two values both hold, as deep as they go (none where either has none).
fn delta(a: &Value, b: &Value) -> Value {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => Value::Object(a.iter().filter_map(|(k, v)| Some((k.clone(), delta(v, b.get(k)?)))).collect()),
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => json!(round(b - a, 4)),
            _ => Value::Null,
        },
        _ => Value::Null,
    }
}

/// A line a backdrop of what changed: each number of the motion that moved, from A's to B's.
fn changes(quality: &str, a: &Report, b: &Report) -> Vec<String> {
    let (a, b) = (a.numbers(), b.numbers());
    let mut lines = Vec::new();
    let mut rest = Vec::new();
    let moved = |key: &str, a: &Value, b: &Value| match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) if (y - x).abs() > 5e-4 => Some(format!("{key} {x} -> {y} ({:+})", round(y - x, 4))),
        (None, Some(y)) => Some(format!("{key} - -> {y}")),
        (Some(x), None) => Some(format!("{key} {x} -> -")),
        _ => None,
    };
    for (key, value) in &a {
        match (value, b.get(key)) {
            (Value::Object(one), Some(Value::Object(other))) => {
                let parts: Vec<String> = one.iter().filter_map(|(k, v)| moved(k, v, other.get(k)?)).collect();
                lines.push(format!("{quality} {key}, B against A: {}", if parts.is_empty() { "the same".to_string() } else { parts.join(", ") }));
            }
            (one, Some(other)) => rest.extend(moved(key, one, other)),
            _ => {}
        }
    }
    if !rest.is_empty() {
        lines.push(format!("{quality}, B against A: {}", rest.join(", ")));
    }
    lines
}

/// The findings of `these` that `those` have not (`look::same`: by code, backdrop, layer and target).
fn only<'a>(these: &'a [Finding], those: &[Finding]) -> Vec<&'a Finding> {
    these.iter().filter(|f| !those.iter().any(|o| look::same(o, f))).collect()
}

pub fn compare(args: CompareArgs, game: &Game) -> Result<Value, String> {
    let start = Instant::now();
    let files = Files::read(args.stage.library.as_deref().unwrap_or(&game.library))?;
    // A and B, under names of their own in one library.
    let (mut a, mut b, sources) = match (&args.rev, &args.b) {
        (Some(rev), _) => {
            let (name, bytes) = files.effect(&args.a)?;
            let path = files.path(&args.a);
            let before = at_revision(&path, rev)?;
            ((format!("{name}@{rev}"), before), (name, bytes), [format!("{} at {rev}", path.display()), path.display().to_string()])
        }
        (None, Some(b)) => (files.effect(&args.a)?, files.effect(b)?, [files.path(&args.a).display().to_string(), files.path(b).display().to_string()]),
        (None, None) => return Err("compare: a second effect, or --rev".into()),
    };
    if a.0 == b.0 {
        (a.0, b.0) = (format!("{} (a)", a.0), format!("{} (b)", b.0));
    }
    let names = [a.0.clone(), b.0.clone()];
    let (mut library, layers) = files.open(&[a, b])?;
    // The copies of each its visual target is weighed with (its `beats` and `low`).
    let mut variants = Vec::new();
    for name in &names {
        let id = library.id(name).ok_or_else(|| format!("no effect `{name}`"))?;
        variants.push(Variants::add(&mut library, id));
    }
    let library = library;
    let tidy = |name: &str| name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.@".contains(c) { c } else { '-' }).collect::<String>();
    let plan = Plan::new(&library, &names, &args.stage, game, &["high"], &format!("compare-{}-vs-{}", tidy(&names[0]), tidy(&names[1])))?;
    let references = stage::references(&args.stage.reference)?;
    std::fs::create_dir_all(&plan.out).map_err(|e| format!("{}: {e}", plan.out.display()))?;
    let (ages, backdrops) = (&plan.ages, &plan.backdrops);
    let columns = (args.stage.cols.max(1) as usize).min(ages.len());

    let mut shoot = Shoot::new(&library, &layers, &plan)?;
    let mut sections = Vec::new();
    let mut reports: [Vec<Report>; 2] = [Vec::new(), Vec::new()];
    let mut targets: [Vec<Measured>; 2] = [Vec::new(), Vec::new()];
    for (preset, settings, quality) in &plan.qualities {
        shoot.quality(*settings, *quality)?;
        let film = (args.stage.fps > 0).then(|| plan.out.join(format!("compare.{preset}.mp4")));
        let mut takes = record(&mut shoot, film.as_deref().map(|path| (path, args.stage.fps)), args.stage.masks)?;
        // The sheet: over each backdrop, each run of ages as A's row with B's row under it.
        let blank = Image::new(1, 1, [24, 24, 28, 255]);
        let sheets = if args.stage.masks { vec![("png", false), ("masks.png", true)] } else { vec![("png", false)] };
        let mut written = serde_json::Map::new();
        written.insert("quality".into(), json!(quality.name()));
        written.insert("volumes".into(), json!(shoot.volumetric()));
        written.insert("fog".into(), json!(shoot.fog()));
        written.insert("simulated".into(), json!(shoot.simulated(*quality)));
        for (extension, masks) in sheets {
            let mut cells: Vec<&Image> = Vec::new();
            let mut labels = Vec::new();
            for (row, backdrop) in backdrops.iter().enumerate() {
                for first in (0..ages.len()).step_by(columns) {
                    for (take, name) in takes.iter().zip(&names) {
                        for k in first..first + columns {
                            let pictures = if masks { &take.masks } else { &take.cells };
                            cells.push(if k < ages.len() { &pictures[row * ages.len() + k] } else { &blank });
                            labels.push(if k < ages.len() { format!("{name} {:.2} s {}", ages[k], backdrop.name()) } else { String::new() });
                        }
                    }
                }
            }
            let path = plan.out.join(format!("compare.{preset}.{extension}"));
            stage::sheet(&cells, &labels, columns as u32, if masks { &[] } else { &references }).save(&path)?;
            written.insert(if masks { "masks" } else { "sheet" }.into(), json!(path.display().to_string()));
        }
        written.insert("film".into(), json!(film.map(|path| path.display().to_string())));
        for (((take, subject), reports), (variants, targets)) in takes.iter_mut().zip(&plan.subjects).zip(&mut reports).zip(variants.iter().zip(&mut targets)) {
            let mut report = judged(&library, &plan, subject, preset, &shoot, take);
            // Each held to its own visual target, where its file declares one.
            let target = beats::measure(&mut shoot, &library, subject, variants, preset, *quality)?;
            report.findings.extend(target.findings.iter().cloned());
            reports.push(report);
            targets.push(target);
        }
        sections.push((written, takes, *quality));
    }
    let adapter = shoot.finish()?;
    reports.iter_mut().for_each(|r| look::drift(r));

    let mut qualities = serde_json::Map::new();
    let mut summary = Vec::new();
    for (k, (mut written, takes, quality)) in sections.into_iter().enumerate() {
        let (one, other) = (&reports[0][k], &reports[1][k]);
        let mut sides = [section(&takes[0], one, quality), section(&takes[1], other, quality)];
        for (side, target) in sides.iter_mut().zip([&targets[0][k], &targets[1][k]]) {
            if !target.beats.is_empty() {
                side.insert("beats".into(), json!(target.beats));
            }
            if !target.low.is_empty() {
                side.insert("low".into(), json!(target.low));
            }
        }
        written.insert(
            "delta".into(),
            json!({
                "look": delta(&Value::Object(one.numbers()), &Value::Object(other.numbers())),
                "peak": delta(&sides[0]["peak"], &sides[1]["peak"]),
            }),
        );
        written.insert("only_a".into(), json!(only(&one.findings, &other.findings)));
        written.insert("only_b".into(), json!(only(&other.findings, &one.findings)));
        let [a, b] = sides;
        written.insert("a".into(), Value::Object(a));
        written.insert("b".into(), Value::Object(b));
        for (side, report, target) in [("A", one, &targets[0][k]), ("B", other, &targets[1][k])] {
            summary.extend(report.lines().into_iter().chain(target.lines.iter().cloned()).map(|line| format!("{side} {line}")));
        }
        summary.extend(changes(&one.quality, one, other));
        qualities.insert(one.quality.clone(), Value::Object(written));
    }
    // Each side's findings: what its data alone shows, then what its pictures do.
    let merged: Vec<Vec<Finding>> = reports
        .iter()
        .zip(&plan.subjects)
        .map(|(reports, subject)| {
            let fixed = lint::findings(&library, subject.effect);
            look::merged(fixed.iter().chain(reports.iter().flat_map(|r| &r.findings)))
        })
        .collect();
    let about = |k: usize| {
        let effect = library.effect(plan.subjects[k].effect);
        json!({ "effect": names[k], "file": sources[k], "about": effect.about, "duration": finite(effect.duration), "size": round(effect.size as f64, 3) })
    };
    // Whether B, the one after, is within the bar.
    let over = over(qualities.values().map(|quality| &quality["b"]));
    let (warn, note) = look::counts(&merged[1]);
    let mut report = serde_json::Map::new();
    report.insert("ok".into(), json!(look::passes(warn, over, args.strict)));
    report.insert("warn".into(), json!(warn));
    report.insert("note".into(), json!(note));
    report.insert("over".into(), json!(over));
    report.insert("a".into(), about(0));
    report.insert("b".into(), about(1));
    report.extend(plan.json());
    report.insert(
        "findings".into(),
        json!({ "a": merged[0], "b": merged[1], "only_a": only(&merged[0], &merged[1]), "only_b": only(&merged[1], &merged[0]) }),
    );
    report.insert("summary".into(), json!(summary));
    report.insert("qualities".into(), Value::Object(qualities));
    report.insert("out".into(), json!(plan.out.display().to_string()));
    report.insert("adapter".into(), json!(adapter));
    report.insert("ms".into(), json!(round(start.elapsed().as_secs_f64() * 1000.0, 0)));
    write(&Value::Object(report), &plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_delta_is_b_less_a_of_every_number_both_hold() {
        let a = json!({ "dark": { "peak": 0.25, "attack": 0.1, "pop": null }, "area": 0.5, "only_a": 1 });
        let b = json!({ "dark": { "peak": 0.5, "attack": null, "pop": 0.4 }, "area": 0.25, "only_b": 2 });
        assert_eq!(delta(&a, &b), json!({ "dark": { "peak": 0.25, "attack": null, "pop": null }, "area": -0.25 }));
    }

    #[test]
    fn the_findings_one_has_and_the_other_has_not() {
        let finding = |code, backdrop| Finding { severity: "warn", code, source: "measured", message: String::new(), quality: "high".into(), milder: None, layer: None, backdrop, age: None, target: None };
        let a = [finding("whiteout", Some("dark")), finding("pop-out", Some("dark"))];
        let b = [finding("pop-out", Some("dark")), finding("pop-out", Some("bright"))];
        assert_eq!(only(&a, &b).iter().map(|f| (f.code, f.backdrop)).collect::<Vec<_>>(), vec![("whiteout", Some("dark"))]);
        assert_eq!(only(&b, &a).iter().map(|f| (f.code, f.backdrop)).collect::<Vec<_>>(), vec![("pop-out", Some("bright"))]);
    }
}
