//! `integra vfx explain <effect>`: an effect as the engine sees it, for whoever did not write it:
//! its file worked out (params put in, the effects it uses laid into it: `Effect::flat`), where
//! each layer came from ([`origin`]: the `use`s that brought it, by its `a/b/layer` name), a text
//! timeline ([`timeline`]: a row a layer, its window as a bar over the effect's span), what each
//! quality draws of it and what that costs against the budget (counts, screens of the picture, and
//! milliseconds on the reference GPU, in all and layer by layer: [`super::drawn`], no renderer),
//! its visual target (`target`: its beats and what `low` names, each resolved to the layers
//! `preview` weighs), and its static findings. One call, milliseconds.

use std::collections::BTreeMap;
use std::path::PathBuf;

use integra_vfx::{Effect, EffectId, Layer, Library, Look, Quality, Role, Roles, What, Without};
use serde_json::{Value, json};

use super::library::Files;
use super::stage::{Plan, StageArgs};
use super::drawn::Preset;
use super::{Game, drawn, finite, lint, round};

#[derive(clap::Args)]
pub struct ExplainArgs {
    /// The effect, by name (`effects/<name>.json` of the library), or an effect file's path
    /// (read in its place, or beside the library's).
    pub effect: String,
    /// The library (default: the game's).
    #[arg(long)]
    pub library: Option<PathBuf>,
    /// Leave out the expanded JSON (`flat`): the timeline, the layers, the costs and the findings
    /// alone.
    #[arg(long)]
    pub brief: bool,
}

/// How many characters wide a timeline's bars are.
const BAR: usize = 40;

/// What a layer draws, in a few words: its kind and what of that kind (`sprites spark`,
/// `sprites book smoke_puff`, `ribbon arc`, `mesh disc`, `volume cone`).
pub fn what(library: &Library, layer: &Layer) -> String {
    let lower = |name: String| name.to_lowercase();
    match &layer.what {
        What::Sprites(e) => {
            let trailed = match (&e.trail, &e.sim) {
                (Some(_), Some(_)) => " + trail, simulated",
                (Some(_), None) => " + trail",
                (None, Some(_)) => " simulated",
                (None, None) => "",
            };
            match e.look {
                Look::Book { book, .. } => {
                    let name = library.textures.iter().find(|t| t.book == Some(book)).map_or("?", |t| t.name.as_str());
                    format!("sprites book {name}{}{}", if e.distort.is_some() { " (distortion)" } else { "" }, if e.sim.is_some() { " simulated" } else { "" })
                }
                Look::Particle(sprite) => format!("sprites {}{trailed}", lower(format!("{sprite:?}"))),
                Look::Effect(sprite) => format!("sprites {}{trailed}", lower(format!("{sprite:?}"))),
                Look::Trail => "sprites none (trails)".into(),
            }
        }
        What::Ribbon(r) => format!("ribbon {}", lower(format!("{:?}", r.source))),
        What::Mesh(m) => format!("mesh {}", lower(format!("{:?}", m.shape))),
        What::Light(_) => "light".into(),
        What::Fog(_) => "fog".into(),
        What::Volume(v) if v.cone => "volume cone".into(),
        What::Volume(v) => format!("volume {}", lower(format!("{:?}", v.shape))),
        What::Decal(d) => format!("decal {}", lower(format!("{:?}", d.kind))),
        What::Debris(d) => {
            let names: Vec<&str> = d.pieces.iter().map(|p| library.pieces[*p as usize].name.as_str()).collect();
            format!("debris {}", names.join(" "))
        }
    }
}

/// A layer's role as its shares: `gameplay`, or `identity 33% cosmetic 67%`.
pub fn roles(role: &Roles) -> String {
    match role.single() {
        Some(one) => one.name().to_string(),
        None => Role::ALL
            .into_iter()
            .filter(|r| role.share(*r) > 0.0)
            .map(|r| format!("{} {:.0}%", r.name(), role.share(r) * 100.0))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

/// The presets that draw a layer, and how much of it where it is thinned (`low 60%, medium 85%,
/// high, max`; `all`), then whether it is a volume, fog or a decal or stands in for one: each is
/// drawn only at the presets whose renderer does, or does not, draw volumes, fog or decals.
pub fn drawn_at(layer: &Layer, presets: &[Preset]) -> String {
    let kept: Vec<(&str, f32)> = presets
        .iter()
        .filter_map(|preset| match drawn::gate(layer, preset.quality, preset.volumetric, preset.fog, preset.simulated, preset.decals) {
            (None, share) => Some((preset.name.as_str(), share)),
            _ => None,
        })
        .collect();
    let mut said = if kept.len() == presets.len() && kept.iter().all(|(_, share)| *share >= 1.0) {
        "all".to_string()
    } else if kept.is_empty() {
        "none".to_string()
    } else {
        let each = kept.iter().map(|(name, share)| if *share >= 1.0 { name.to_string() } else { format!("{name} {:.0}%", share * 100.0) });
        each.collect::<Vec<_>>().join(", ")
    };
    said += match (&layer.what, layer.without) {
        (What::Volume(_), Some(Without::Fog)) => " (a volume standing in for fog: where volumes are drawn and fog is not)",
        (What::Volume(_), _) => " (a volume: where volumes are drawn)",
        (What::Fog(_), Some(Without::Volumes)) => " (fog standing in for a volume: where fog is drawn and volumes are not)",
        (What::Fog(_), _) => " (fog: where fog is drawn)",
        (_, Some(Without::Volumes)) => " (a stand-in: where volumes are not drawn)",
        (_, Some(Without::Fog)) => " (a stand-in: where fog is not drawn)",
        (_, Some(Without::Simulation)) => " (a stand-in: where nothing simulates)",
        (What::Decal(_), _) => " (a decal: where decals are drawn, WebGPU from medium)",
        (_, Some(Without::Decals)) => " (a stand-in: where decals are not drawn, low and WebGL2)",
        (What::Sprites(e), None) if e.sim.is_some() => " (simulated where the renderer simulates, at high and max; in closed form elsewhere)",
        (_, None) => "",
    };
    said
}

/// How long what a layer drew at its window's end is still there, seconds: an emitter's longest
/// life, a trailing ribbon's length.
fn lives(layer: &Layer) -> f32 {
    match &layer.what {
        What::Sprites(e) => e.life.most + e.sim.as_ref().and_then(|s| s.collide.as_ref()?.rest).unwrap_or(0.0),
        What::Debris(d) => d.life.most,
        What::Ribbon(r) if !r.source.spans() => r.length,
        _ => 0.0,
    }
}

/// `effect` over `span` seconds as text, a row a layer under a heading: its name, what it draws,
/// its role, its window as a bar (`#` its window, `-` what it spawned living on, `.` nothing),
/// the window in seconds, and which of `presets` draw it. The last row says how to read it.
pub fn timeline(library: &Library, effect: &Effect, span: f32, presets: &[Preset]) -> Vec<String> {
    let rows: Vec<[String; 5]> = effect
        .layers
        .iter()
        .map(|layer| {
            let end = layer.end.min(effect.duration);
            let gone = end + lives(layer);
            let bar: String = (0..BAR)
                .map(|k| {
                    let (from, to) = (span * k as f32 / BAR as f32, span * (k + 1) as f32 / BAR as f32);
                    if layer.start < to && end > from {
                        '#'
                    } else if end <= from && gone > from {
                        '-'
                    } else {
                        '.'
                    }
                })
                .collect();
            let until = if end.is_finite() { format!("{end:.2}") } else { "kept".to_string() };
            let window = match lives(layer) {
                tail if tail > 0.0 => format!("{:.2}-{until} s, +{tail:.2} s", layer.start),
                _ => format!("{:.2}-{until} s", layer.start),
            };
            [layer.name.clone(), what(library, layer), roles(&layer.role), format!("|{bar}|  {window}"), drawn_at(layer, presets)]
        })
        .collect();
    let end = format!("{span:.2} s");
    let scale = format!("|0 s{:>width$}|  window", end, width = BAR - 3);
    let heading = ["layer".to_string(), "draws".to_string(), "role".to_string(), scale, "drawn at (presets)".to_string()];
    let widths: Vec<usize> = (0..4).map(|c| rows.iter().chain([&heading]).map(|row| row[c].chars().count()).max().unwrap_or(0)).collect();
    let line = |row: &[String; 5]| {
        let cells: Vec<String> = (0..4).map(|c| format!("{:<width$}", row[c], width = widths[c])).collect();
        format!("{}  {}", cells.join("  "), row[4]).trim_end().to_string()
    };
    let mut lines = vec![line(&heading)];
    lines.extend(rows.iter().map(line));
    let duration = if effect.duration.is_finite() { format!("{:.2} s", effect.duration) } else { "none (played as long as it is kept)".to_string() };
    lines.push(format!(
        "# its window (emitters spawn, the rest is drawn), - what it spawned living on, . nothing; duration {duration}, the last of it gone by {end}{}",
        if effect.duration.is_finite() { "" } else { " of this look at it" }
    ));
    lines
}

/// A `use` that brought a layer: the name it was used under, the effect used, the params set,
/// and how many times its authored size it was laid in at (the `use`'s `scale`, else its `size`
/// or the using effect's over the used one's; none where one of them is worked out from a param).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Via {
    #[serde(rename = "as")]
    pub name: String,
    #[serde(rename = "use")]
    pub effect: String,
    pub with: Value,
    pub scale: Option<f64>,
}

/// Where a layer came from: the `use`s that laid it in, outermost first, and the effect whose
/// file writes it, under which name.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Origin {
    pub via: Vec<Via>,
    pub file: String,
    pub layer: String,
}

/// Where layer `layer` (`a/b/name`: each `use`'s name, then its own) of `effect` came from, read
/// off the effect files as they are written (`files`: each by name).
pub fn origin(files: &BTreeMap<String, Value>, effect: &str, layer: &str) -> Origin {
    let mut found = Origin { via: Vec::new(), file: effect.to_string(), layer: layer.to_string() };
    // An effect's authored size, where its file writes a number (1 where it writes none).
    let size = |effect: &str| files.get(effect).and_then(|file| file.get("size").map_or(Some(1.0), Value::as_f64));
    loop {
        let layers = files.get(&found.file).and_then(|file| file["layers"].as_array());
        let own = |l: &&Value| l.get("use").is_none() && l["name"].as_str() == Some(found.layer.as_str());
        if layers.is_none_or(|layers| layers.iter().any(|l| own(&l))) {
            return found;
        }
        // The `use` whose name its own starts with (a used effect's nameless layer has that name whole).
        let used = layers.into_iter().flatten().find_map(|l| {
            let effect = l["use"].as_str()?;
            let name = l["name"].as_str().unwrap_or(effect);
            let rest = found.layer.strip_prefix(name)?;
            let scale = match (l.get("scale"), l.get("size")) {
                (Some(scale), _) => scale.as_f64(),
                (None, Some(fitted)) => fitted.as_f64().zip(size(effect)).map(|(to, from)| to / from),
                (None, None) => size(&found.file).zip(size(effect)).map(|(to, from)| to / from),
            };
            (rest.is_empty() || rest.starts_with('/')).then(|| (Via { name: name.to_string(), effect: effect.to_string(), with: l["with"].clone(), scale }, rest))
        });
        let Some((via, rest)) = used else { return found };
        (found.file, found.layer) = (via.effect.clone(), rest.trim_start_matches('/').to_string());
        found.via.push(via);
    }
}

/// The effects of `library` that use `effect`, each once.
pub fn used_by<'a>(library: &'a Library, effect: &str) -> Vec<&'a str> {
    library.effects().map(|(_, e)| e).filter(|e| e.uses.iter().any(|u| u == effect)).map(|e| e.name.as_str()).collect()
}

/// An effect's params as a tool lists them: what a `use` may set, with what each is when nothing does.
pub fn params(effect: &Effect) -> Vec<Value> {
    effect.params.iter().map(|p| json!({ "name": p.name, "default": p.default, "about": p.about })).collect()
}

/// One layer as the engine holds it: what it is, when, where it came from.
fn layer(library: &Library, files: &BTreeMap<String, Value>, effect: &Effect, layer: &Layer) -> Value {
    let end = layer.end.min(effect.duration);
    json!({
        "name": layer.name,
        "draws": what(library, layer),
        "role": roles(&layer.role),
        "window": [round(layer.start as f64, 3), finite(end)],
        "lives_on": round(lives(layer) as f64, 3),
        "at_least": layer.at_least.map(Quality::name),
        "below": layer.below.map(Quality::name),
        "period": layer.period,
        "without": layer.without.map(Without::name),
        "from": origin(files, &effect.name, &layer.name),
    })
}

/// Everything `explain` says of `effect` of `library` (`files`: the effect files as written;
/// `plan`: the stage it is costed on).
pub fn explained(library: &Library, files: &BTreeMap<String, Value>, effect: EffectId, plan: &Plan, flat: bool) -> Value {
    let id = effect;
    let effect = library.effect(id);
    let mut qualities = serde_json::Map::new();
    let presets = drawn::presets(plan);
    for at in drawn::drawn(library, plan) {
        let mut section = at.cost();
        let layers = at.layers(effect);
        section["drawn"] = json!(layers.iter().filter(|l| l["drawn"] == true).count());
        section["layers"] = json!(layers);
        qualities.insert(at.preset.clone(), section);
    }
    let findings = lint::rows(library, &[id]);
    let (warn, note) = lint::counts(&findings);
    let mut report = serde_json::Map::new();
    report.insert("effect".into(), json!(effect.name));
    report.insert("about".into(), json!(effect.about));
    report.insert("part".into(), json!(effect.part));
    report.insert("duration".into(), finite(effect.duration));
    report.insert("size".into(), json!(round(effect.size as f64, 3)));
    report.insert("lasts".into(), finite(integra_vfx::lasts(library, id)));
    report.insert("trails".into(), json!(effect.trails()));
    report.insert("params".into(), json!(params(effect)));
    report.insert("uses".into(), json!(effect.uses));
    report.insert("used_by".into(), json!(used_by(library, &effect.name)));
    report.insert("timeline".into(), json!(timeline(library, effect, plan.span, &presets)));
    // Its visual target, each name it gives resolved to the layers `preview` weighs.
    let named = |places: &[usize]| places.iter().map(|p| effect.layers[*p].name.as_str()).collect::<Vec<_>>();
    let mut target = super::beats::declared(effect, None);
    for (beat, value) in effect.beats.iter().zip(target["beats"].as_array_mut().into_iter().flatten()) {
        value["lead_layers"] = json!(named(&beat.lead));
        value["over_layers"] = json!(named(&beat.over));
    }
    target["low"] = json!(effect.low.iter().map(|s| json!({ "name": s.name, "layers": named(&s.layers) })).collect::<Vec<_>>());
    target["reference"] = json!(effect.reference);
    report.insert("target".into(), target);
    report.insert("layers".into(), json!(effect.layers.iter().map(|l| layer(library, files, effect, l)).collect::<Vec<_>>()));
    report.insert("qualities".into(), Value::Object(qualities));
    report.insert("stage".into(), Value::Object(plan.json()));
    report.insert("findings".into(), json!({ "warn": warn, "note": note, "static": findings }));
    if flat {
        report.insert("flat".into(), effect.flat.clone());
    }
    Value::Object(report)
}

pub fn explain(args: ExplainArgs, game: &Game) -> Result<Value, String> {
    let files = Files::read(args.library.as_deref().unwrap_or(&game.library))?;
    let named = [files.effect(&args.effect)?];
    let (library, ids) = files.named(&named)?;
    let name = named[0].0.clone();
    let plan = Plan::new(&library, std::slice::from_ref(&name), &StageArgs::defaults(), game, &["low", "medium", "high", "max"], &name)?;
    let mut report = explained(&library, &files.values(&named), ids[0], &plan, !args.brief);
    report["file"] = json!(files.path(&args.effect).display().to_string());
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfx::library::fixture;

    const PART: &str = r#"{ "part": true, "duration": 1, "size": 1, "params": { "count": 4 }, "layers": [
        { "name": "sparks", "role": { "identity": 1, "cosmetic": 3 }, "kind": "sprites", "sprite": "spark", "end": 0.25,
          "spawn": { "burst": "$count" }, "life": [0.5, 1], "alpha": [1, 0] } ] }"#;
    const BURST: &str = r#"{ "duration": 2, "size": 2, "layers": [
        { "name": "flash", "role": "gameplay", "kind": "light", "end": 0.5, "intensity": [4, 0], "radius": 6 },
        { "use": "shower", "name": "debris", "start": 1, "with": { "count": 9 } },
        { "name": "dust", "kind": "volume", "shape": "ball", "start": 0.5, "density": [1, 0] },
        { "name": "puffs", "role": "cosmetic", "kind": "sprites", "sprite": "puff", "without": "volumes", "at_least": "medium",
          "start": 0.5, "end": 1, "spawn": { "rate": 4 }, "life": 0.5, "alpha": [1, 0] } ] }"#;

    #[test]
    fn the_timeline_is_a_row_a_layer_with_its_window_as_a_bar() {
        let library = fixture(&[("shower", PART), ("burst", BURST)]);
        let effect = library.effect(library.id("burst").unwrap());
        // The game's presets: the two finest draw volumes.
        let presets: Vec<Preset> =
            Quality::ALL.into_iter().map(|quality| Preset { name: quality.name().into(), quality, volumetric: quality >= Quality::High, fog: quality >= Quality::High, simulated: quality >= Quality::High, decals: true }).collect();
        // Over 5 s, a bar's character is an eighth of a second.
        let lines = timeline(&library, effect, 5.0, &presets);
        assert_eq!(lines.len(), effect.layers.len() + 2, "a heading, a row a layer, how to read it");
        assert!(lines[0].starts_with("layer") && lines[0].contains("|0 s") && lines[0].contains("5.00 s|"), "{}", lines[0]);
        let bar = |line: &str| line.split('|').nth(1).unwrap().to_string();
        assert!(lines.iter().take(5).all(|line| bar(line).chars().count() == BAR), "{lines:#?}");
        // The light: its window alone.
        assert!(lines[1].starts_with("flash"), "{}", lines[1]);
        assert_eq!(bar(&lines[1]), format!("{}{}", "#".repeat(4), ".".repeat(36)));
        assert!(lines[1].contains("0.00-0.50 s") && lines[1].ends_with(" all"), "{}", lines[1]);
        // The used part's layer: named under its use, started with it, what it spawned living on.
        assert!(lines[2].starts_with("debris/sparks") && lines[2].contains("sprites spark"), "{}", lines[2]);
        assert!(lines[2].contains("identity 25% cosmetic 75%"), "{}", lines[2]);
        assert_eq!(bar(&lines[2]), format!("{}##{}{}", ".".repeat(8), "-".repeat(8), ".".repeat(22)));
        assert!(lines[2].contains("1.00-1.25 s, +1.00 s"), "{}", lines[2]);
        assert!(lines[2].ends_with("low 15%, medium 59%, high, max"), "{}", lines[2]);
        // The volume and its stand-in, each where it is drawn.
        assert!(lines[3].contains("volume ball") && lines[3].ends_with("  high, max (a volume: where volumes are drawn)"), "{}", lines[3]);
        assert!(lines[4].ends_with("  medium 50% (a stand-in: where volumes are not drawn)"), "{}", lines[4]);
        assert!(lines[5].contains("duration 2.00 s"), "{}", lines[5]);
    }

    #[test]
    fn a_layer_is_traced_back_through_the_uses_that_brought_it() {
        let files: BTreeMap<String, Value> = [
            ("shower", PART),
            ("burst", BURST),
            ("storm", r#"{ "layers": [ { "use": "burst", "with": {} }, { "name": "rain", "kind": "fog" } ] }"#),
        ]
        .into_iter()
        .map(|(name, text)| (name.to_string(), serde_json::from_str(text).unwrap()))
        .collect();
        let own = origin(&files, "burst", "flash");
        assert_eq!((own.via.len(), own.file.as_str(), own.layer.as_str()), (0, "burst", "flash"));
        let used = origin(&files, "burst", "debris/sparks");
        // (Fitted to the burst's size, 2 m, from the part's 1 m.)
        assert_eq!(used.via, vec![Via { name: "debris".into(), effect: "shower".into(), with: json!({ "count": 9 }), scale: Some(2.0) }]);
        assert_eq!((used.file.as_str(), used.layer.as_str()), ("shower", "sparks"));
        // Through two uses, the outer one under the used effect's own name.
        let deep = origin(&files, "storm", "burst/debris/sparks");
        assert_eq!(deep.via.iter().map(|v| (v.name.as_str(), v.effect.as_str())).collect::<Vec<_>>(), vec![("burst", "burst"), ("debris", "shower")]);
        assert_eq!((deep.file.as_str(), deep.layer.as_str()), ("shower", "sparks"));
    }

    #[test]
    fn each_quality_says_what_it_draws_of_a_layer_or_why_not() {
        let library = fixture(&[("shower", PART), ("burst", BURST)]);
        let effect = library.effect(library.id("burst").unwrap());
        let (volume, puffs) = (&effect.layers[2], &effect.layers[3]);
        assert_eq!(drawn::gate(volume, Quality::High, true, true, false, true), (None, 1.0));
        assert!(drawn::gate(volume, Quality::Low, false, false, false, true).0.unwrap().contains("stand-in"));
        assert!(drawn::gate(puffs, Quality::High, true, true, false, true).0.unwrap().contains("the volume is drawn"));
        assert_eq!(drawn::gate(puffs, Quality::Low, false, false, false, true).0.as_deref(), Some("`at_least` medium"));
        assert_eq!(drawn::gate(puffs, Quality::Medium, false, false, false, true), (None, 0.5));
        // Fog and what stands in for it, by whether the renderer has volumetric light.
        let misty = fixture(&[("misty", r#"{ "duration": 1, "layers": [
            { "name": "mist", "kind": "fog", "radius": 2, "density": 0.5 },
            { "name": "wisps", "kind": "sprites", "sprite": "puff", "without": "fog", "spawn": { "burst": 3 }, "life": 1, "alpha": [1, 0] } ] }"#)]);
        let effect = misty.effect(misty.id("misty").unwrap());
        let (mist, wisps) = (&effect.layers[0], &effect.layers[1]);
        assert_eq!(drawn::gate(mist, Quality::High, false, true, false, true), (None, 1.0));
        assert!(drawn::gate(mist, Quality::High, true, false, false, true).0.unwrap().contains("fog is not drawn here"));
        assert!(drawn::gate(wisps, Quality::High, false, true, false, true).0.unwrap().contains("the fog is drawn"));
        assert_eq!(drawn::gate(wisps, Quality::Medium, false, false, false, true), (None, 0.85));
        let presets = [Preset { name: "medium".into(), quality: Quality::Medium, volumetric: false, fog: false, simulated: false, decals: true }, Preset { name: "high".into(), quality: Quality::High, volumetric: true, fog: true, simulated: true, decals: true }];
        assert_eq!(drawn_at(mist, &presets), "high (fog: where fog is drawn)");
        assert_eq!(drawn_at(wisps, &presets), "medium 85% (a stand-in: where fog is not drawn)");
        // A decal from `medium` up where the renderer draws decals, as `integra_vfx::play` plays it;
        // its stand-in at `low`, and wherever the renderer draws none.
        let marked = fixture(&[("marked", r#"{ "duration": 1, "layers": [
            { "name": "char", "kind": "decal", "mark": "scorch", "radius": 1 },
            { "name": "disc", "kind": "mesh", "shape": "disc", "without": "decals", "material": { "texture": "noise", "ramp": "fire" } } ] }"#)]);
        let effect = marked.effect(marked.id("marked").unwrap());
        let (char, disc) = (&effect.layers[0], &effect.layers[1]);
        assert_eq!(drawn::gate(char, Quality::Medium, false, false, false, true), (None, 1.0));
        assert!(drawn::gate(char, Quality::Low, false, false, false, true).0.unwrap().contains("decals are not drawn here"));
        assert_eq!(drawn::gate(disc, Quality::Low, false, false, false, true), (None, 1.0));
        assert!(drawn::gate(disc, Quality::Medium, false, false, false, true).0.unwrap().contains("the decal is drawn"));
        assert_eq!(drawn::gate(disc, Quality::Medium, false, false, false, false), (None, 1.0));
        assert_eq!(used_by(&library, "shower"), vec!["burst"]);
    }
}
