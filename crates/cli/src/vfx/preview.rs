//! `integra vfx preview`: one effect on the stage at each quality asked for: a contact sheet and
//! a film per quality, the qualities side by side, and `report.json` (what it costs, what it
//! looks like, what is wrong with it).

use std::time::Instant;

use integra_vfx::{Budget, Library, Quality};
use serde_json::{Value, json};

use super::beats::{self, Variants};
use super::library::Files;
use super::look::{self, Context, Report};
use super::shoot::{Shoot, Take, record};
use super::stage::{self, Plan, StageArgs, Subject};
use super::{Game, drawn, finite, lint, round};
use crate::image::raster::Image;

#[derive(clap::Args)]
pub struct PreviewArgs {
    /// The effect, by name (`effects/<name>.json` of the library), or an effect file's path
    /// (read in its place, or beside the library's).
    pub effect: String,
    /// Hold it to the bar: fail (exit non-zero, `ok` false) if any `warn` finding stands, static
    /// or measured, or anything is over its budget at a quality drawn (default: succeed whatever is
    /// found, as while iterating).
    #[arg(long)]
    pub strict: bool,
    #[command(flatten)]
    pub stage: StageArgs,
}

/// What `take` of `subject` at the quality named `preset` looks like (its pictures and series
/// are taken out of it).
pub fn judged(library: &Library, plan: &Plan, subject: &Subject, preset: &str, shoot: &Shoot, take: &mut Take) -> Report {
    let effect = library.effect(subject.effect);
    let context = Context {
        quality: preset,
        size: effect.size * plan.stage.scale,
        moving: plan.stage.speed > 0.0,
        // A part is judged in what uses it.
        hides: effect.hides || effect.part,
        until: Some(subject.until.min(effect.duration)).filter(|age| age.is_finite()),
        ends: subject.lasts.is_finite().then_some(subject.lasts),
        span: plan.span,
    };
    Report::new(&context, shoot.thresholds, shoot.noise, std::mem::take(&mut take.pictures), std::mem::take(&mut take.series))
}

/// One effect at one quality as the report says it: what it costs against the budget, what it
/// looks like, what is wrong with it.
pub fn section(take: &Take, report: &Report, quality: Quality) -> serde_json::Map<String, Value> {
    let budget = Budget::of(quality);
    let mut map = serde_json::Map::new();
    map.insert("peak".into(), json!(take.most));
    map.insert("ms".into(), drawn::ms(&take.most, quality));
    map.insert("budget".into(), json!(budget));
    map.insert("over".into(), json!(take.most.over(&budget)));
    map.insert("ages".into(), json!(take.costs.iter().map(|(age, cost)| json!({ "age": round(*age as f64, 3), "cost": cost })).collect::<Vec<_>>()));
    map.insert("look".into(), report.json());
    map.insert("findings".into(), json!(report.findings));
    map
}

/// How many things are over the budget in `sections` (each a quality's [`section`]: its `over`),
/// all told.
pub fn over<'a>(sections: impl Iterator<Item = &'a Value>) -> usize {
    sections.map(|section| section["over"].as_array().map_or(0, Vec::len)).sum()
}

/// A report as the command answers with it: all of it but every picture's numbers and the
/// frame-by-frame timelines, which are the file's (`report`: where it is).
pub fn brief(report: &Value, path: &std::path::Path) -> Value {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(map) => {
                if let Some(Value::Object(look)) = map.get_mut("look") {
                    look.remove("pictures");
                    for motion in look.get_mut("motion").and_then(Value::as_object_mut).into_iter().flat_map(|m| m.values_mut()) {
                        motion.as_object_mut().map(|m| m.remove("timeline"));
                    }
                }
                map.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut brief = report.clone();
    strip(&mut brief);
    brief["report"] = json!(path.display().to_string());
    brief
}

pub fn write(report: &Value, plan: &Plan) -> Result<Value, String> {
    let path = plan.out.join("report.json");
    std::fs::write(&path, serde_json::to_string_pretty(report).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(brief(report, &path))
}

pub fn preview(args: PreviewArgs, game: &Game) -> Result<Value, String> {
    let start = Instant::now();
    let files = Files::read(args.stage.library.as_deref().unwrap_or(&game.library))?;
    let (name, bytes) = files.effect(&args.effect)?;
    let (mut library, layers) = files.open(&[(name.clone(), bytes)])?;
    // The copies of it its visual target is weighed with (its `beats` and `low`).
    let id = library.id(&name).ok_or_else(|| format!("no effect `{name}`"))?;
    let variants = Variants::add(&mut library, id);
    let library = library;
    let plan = Plan::new(&library, std::slice::from_ref(&name), &args.stage, game, &["low", "medium", "high", "max"], &name)?;
    // The pictures it must stand beside: those asked for, else its file's `reference` where that
    // is a picture.
    let reference = beats::reference(library.effect(id), &plan.library);
    let mut references = stage::references(&args.stage.reference)?;
    if let Some((path, true, true)) = &reference
        && references.is_empty()
    {
        references = stage::references(std::slice::from_ref(path))?;
    }
    std::fs::create_dir_all(&plan.out).map_err(|e| format!("{}: {e}", plan.out.display()))?;
    let subject = &plan.subjects[0];
    let effect = library.effect(subject.effect);
    let (ages, backdrops) = (&plan.ages, &plan.backdrops);

    let mut shoot = Shoot::new(&library, &layers, &plan)?;
    let mut sections = Vec::new();
    let mut reports = Vec::new();
    let mut by_quality: Vec<(String, Vec<Image>)> = Vec::new();
    let mut targets = Vec::new();
    for (preset, settings, quality) in &plan.qualities {
        shoot.quality(*settings, *quality)?;
        let film = (args.stage.fps > 0).then(|| plan.out.join(format!("{name}.{preset}.mp4")));
        let mut take = record(&mut shoot, film.as_deref().map(|path| (path, args.stage.fps)), args.stage.masks)?.remove(0);
        // The sheet: the ages across, a row of them over each backdrop.
        let labels: Vec<String> = backdrops
            .iter()
            .flat_map(|backdrop| {
                let over = if backdrops.len() > 1 { format!(" {}", backdrop.name()) } else { String::new() };
                ages.iter().map(move |age| format!("{age:.2} s{over}"))
            })
            .collect();
        let columns = args.stage.cols.max(1);
        let sheet_path = plan.out.join(format!("{name}.{preset}.png"));
        stage::sheet(&take.cells.iter().collect::<Vec<_>>(), &labels, columns, &references).save(&sheet_path)?;
        let mut files = serde_json::Map::new();
        files.insert("quality".into(), json!(quality.name()));
        // Whether its `volume` layers were played (the renderer draws volumes) or their stand-ins.
        files.insert("volumes".into(), json!(shoot.volumetric()));
        // And whether its `fog` layers were (the renderer has volumetric light) or theirs.
        files.insert("fog".into(), json!(shoot.fog()));
        // And whether its `decal` layers were (the renderer draws decals) or theirs.
        files.insert("decals".into(), json!(shoot.decals()));
        // And whether its simulated layers were stepped (at `high` and `max` with the compute tier), and where.
        files.insert("simulated".into(), json!(shoot.simulated(*quality)));
        files.insert("sheet".into(), json!(sheet_path.display().to_string()));
        files.insert("film".into(), json!(film.map(|path| path.display().to_string())));
        if args.stage.masks {
            let path = plan.out.join(format!("{name}.{preset}.masks.png"));
            stage::sheet(&take.masks.iter().collect::<Vec<_>>(), &labels, columns, &[]).save(&path)?;
            files.insert("masks".into(), json!(path.display().to_string()));
        }
        let mut report = judged(&library, &plan, subject, preset, &shoot, &mut take);
        // Its visual target, where its file declares one: each beat, and what `low` names.
        let target = beats::measure(&mut shoot, &library, subject, &variants, preset, *quality)?;
        report.findings.extend(target.findings.iter().cloned());
        reports.push(report);
        targets.push(target);
        // A row of the comparison: up to six ages over the first backdrop.
        let step = (ages.len() as f32 / 6.0).ceil().max(1.0) as usize;
        by_quality.push((preset.clone(), take.cells.iter().take(ages.len()).step_by(step).cloned().collect()));
        sections.push((files, take, *quality));
    }
    let adapter = shoot.finish()?;
    look::drift(&mut reports);

    // The qualities side by side: a row each, the same ages.
    let mut compare = Value::Null;
    if by_quality.len() > 1 {
        let cols = by_quality[0].1.len() as u32;
        let step = (ages.len() as f32 / 6.0).ceil().max(1.0) as usize;
        let mut cells = Vec::new();
        let mut labels = Vec::new();
        for (preset, row) in &by_quality {
            for (k, image) in row.iter().enumerate() {
                cells.push(image.scaled(0.75, true));
                labels.push(format!("{preset} {:.2} s", ages[k * step]));
            }
        }
        let path = plan.out.join(format!("{name}.qualities.png"));
        stage::sheet(&cells.iter().collect::<Vec<_>>(), &labels, cols, &references).save(&path)?;
        compare = json!(path.display().to_string());
    }
    let mut qualities = serde_json::Map::new();
    for (((mut files, take, quality), report), target) in sections.into_iter().zip(&reports).zip(&targets) {
        files.extend(section(&take, report, quality));
        if !target.beats.is_empty() {
            files.insert("beats".into(), json!(target.beats));
        }
        if !target.low.is_empty() {
            files.insert("low".into(), json!(target.low));
        }
        qualities.insert(report.quality.clone(), Value::Object(files));
    }
    // What the data alone shows, then what the pictures do; and whether that is within the bar.
    let mut fixed = lint::findings(&library, subject.effect);
    if let Some((path, false, _)) = &reference {
        fixed.push(look::Finding {
            severity: "note",
            code: "reference-missing",
            source: "static",
            message: format!(
                "Its file's `reference` is `{}`, and nothing is there (a path is read from the library's folder, `{}`, unless it is absolute): put the clip or picture it was matched against there, or mend the path.",
                path.display(),
                plan.library.display()
            ),
            quality: "any".into(),
            milder: None,
            layer: None,
            backdrop: None,
            age: None,
            target: None,
        });
    }
    let findings = look::merged(fixed.iter().chain(reports.iter().flat_map(|r| &r.findings)));
    let over = over(qualities.values());
    let (warn, note) = look::counts(&findings);
    let mut report = serde_json::Map::new();
    report.insert("ok".into(), json!(look::passes(warn, over, args.strict)));
    report.insert("warn".into(), json!(warn));
    report.insert("note".into(), json!(note));
    report.insert("over".into(), json!(over));
    report.insert("effect".into(), json!(name));
    report.insert("about".into(), json!(effect.about));
    report.insert("duration".into(), finite(effect.duration));
    report.insert("size".into(), json!(round(effect.size as f64, 3)));
    report.extend(plan.json());
    report.insert("findings".into(), json!(findings));
    let lines = reports.iter().zip(&targets).flat_map(|(report, target)| report.lines().into_iter().chain(target.lines.iter().cloned()));
    report.insert("summary".into(), json!(lines.chain(lint::line(&fixed)).collect::<Vec<_>>()));
    report.insert("target".into(), beats::declared(effect, reference.as_ref().map(|(path, found, _)| (path.as_path(), *found))));
    report.insert("qualities".into(), Value::Object(qualities));
    report.insert("compare".into(), compare);
    report.insert("out".into(), json!(plan.out.display().to_string()));
    report.insert("adapter".into(), json!(adapter));
    report.insert("ms".into(), json!(round(start.elapsed().as_secs_f64() * 1000.0, 0)));
    write(&Value::Object(report), &plan)
}
