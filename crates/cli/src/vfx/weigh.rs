//! `integra vfx weigh`: what is heavy, and why. Everything of the game that plays an effect
//! ([`Game::things`]: a skill, a monster, a prop, a weather, the world itself) weighed by what its
//! effects on the screen at once take of a frame at their dearest (`integra_vfx::Scales`: no renderer),
//! each heavy or light by its numbers alone: no file says it of itself. A heavy effect that could not
//! come on gently in a crowd is a `trouble`, and fails the command.

use std::path::PathBuf;

use integra_vfx::{HEAVY_ALWAYS_MS, HEAVY_MS, Library, Scales, Thing};
use serde_json::{Value, json};

use super::library::Files;
use super::{Game, round};

#[derive(clap::Args)]
pub struct WeighArgs {
    /// What to weigh: a thing by its key (`fire-dragon`) or whole name (`technique fire-dragon`), or an
    /// effect, which weighs whatever plays it (default: everything).
    pub names: Vec<String>,
    /// The library (default: the game's).
    #[arg(long)]
    pub library: Option<PathBuf>,
    /// Only what is heavy.
    #[arg(long)]
    pub heavy: bool,
}

/// Whether `thing` is what `name` asks for.
fn asked(thing: &Thing, name: &str) -> bool {
    thing.name == name
        || thing.name.split_once(' ').is_some_and(|(_, key)| key == name)
        || thing.plays.iter().any(|p| p.effect == name)
}

/// `things` weighed, the heaviest first; an error where one plays an effect `library` has not.
fn weighed(library: &Library, things: &[Thing]) -> Result<Vec<Value>, String> {
    let mut scales = Scales::new(library);
    let mut rows = Vec::new();
    for thing in things {
        let beats = scales.beats(thing)?;
        let mut effects = Vec::new();
        for play in &thing.plays {
            let weight = scales.effect(library.id(&play.effect).expect("its beats are weighed"), play.scale);
            effects.push(json!({
                "moment": play.moment,
                "effect": play.effect,
                "beat": play.beat,
                "played": play.starts.len(),
                "ms": round(weight.ms.into(), 2),
                "gameplay_ms": round(weight.always.into(), 2),
                "heavy": weight.heavy(),
                "trouble": weight.trouble(thing.crowd),
            }));
        }
        let (most, dearest) = beats.first().map_or((0.0, None), |(beat, weight)| (weight.ms, weight.heavy().then_some((beat, weight.ms))));
        let why = thing.whole.map(str::to_owned).or_else(|| dearest.map(|(beat, ms)| format!("{ms:.2} ms at once in its `{beat}`")));
        let beats: Vec<Value> = beats
            .iter()
            .map(|(beat, w)| json!({ "beat": beat, "ms": round(w.ms.into(), 2), "gameplay_ms": round(w.always.into(), 2) }))
            .collect();
        let row = json!({ "name": thing.name, "heavy": why.is_some(), "why": why, "crowd": thing.crowd, "beats": beats, "effects": effects });
        rows.push((thing.whole.is_some(), most, row));
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)));
    Ok(rows.into_iter().map(|(.., row)| row).collect())
}

pub fn weigh(args: WeighArgs, game: &Game) -> Result<Value, String> {
    let (library, _, errors) = Files::read(args.library.as_deref().unwrap_or(&game.library))?.chosen(&[])?;
    let mut things = (game.things)();
    if let Some(unknown) = args.names.iter().find(|name| !things.iter().any(|t| asked(t, name))) {
        return Err(format!("nothing of the game is called `{unknown}`, nor plays an effect of that name"));
    }
    things.retain(|thing| args.names.is_empty() || args.names.iter().any(|name| asked(thing, name)));
    let mut rows = weighed(&library, &things)?;
    let heavy = rows.iter().filter(|row| row["heavy"] == true).count();
    let troubles = |row: &Value| row["effects"].as_array().into_iter().flatten().filter(|e| !e["trouble"].is_null()).count();
    let trouble: usize = rows.iter().map(troubles).sum();
    rows.retain(|row| !args.heavy || row["heavy"] == true);
    Ok(json!({
        "ok": trouble == 0 && errors.is_empty(),
        "heavy_ms": round(HEAVY_MS.into(), 2),
        "gameplay_ms": round(HEAVY_ALWAYS_MS.into(), 2),
        "weighed": things.len(),
        "heavy": heavy,
        "trouble": trouble,
        "things": rows,
        "errors": errors,
    }))
}

#[cfg(test)]
mod tests {
    use integra_vfx::{CROWD, Plays};

    use super::*;
    use crate::vfx::library::fixture;

    fn thing(name: &str, effects: &[(&str, f32)], whole: Option<&'static str>) -> Thing {
        let plays = effects.iter().map(|&(e, scale)| Plays { scale, ..Plays::alone("impact", e) }).collect();
        Thing { name: name.into(), plays, crowd: CROWD, whole }
    }

    #[test]
    fn a_thing_is_heavy_by_what_it_plays_or_by_changing_the_whole_picture() {
        let library = fixture(&[
            ("spark", r#"{ "size": 0.2, "duration": 0.2, "layers": [
                { "name": "sparks", "role": "gameplay", "kind": "sprites", "sprite": "spark", "spawn": { "burst": 4 }, "life": 0.2, "size": 0.05 } ] }"#),
        ]);
        let things = [
            thing("technique spark", &[("spark", 1.0)], None),
            thing("weather gale", &[], Some("it turns the whole sky")),
        ];
        let rows = weighed(&library, &things).unwrap();
        assert_eq!((rows[0]["name"].as_str(), rows[0]["heavy"].as_bool()), (Some("weather gale"), Some(true)));
        assert_eq!(rows[0]["why"], "it turns the whole sky");
        assert_eq!((rows[1]["heavy"].as_bool(), rows[1]["why"].is_null()), (Some(false), true));
        assert!(weighed(&library, &[thing("prop x", &[("none", 1.0)], None)]).unwrap_err().contains("no effect `none`"));
    }

    #[test]
    fn a_thing_is_asked_for_by_its_key_its_name_or_an_effect_it_plays() {
        let dragon = thing("technique fire-dragon", &[("fire-dragon-impact", 1.0)], None);
        for name in ["fire-dragon", "technique fire-dragon", "fire-dragon-impact"] {
            assert!(asked(&dragon, name), "{name}");
        }
        assert!(!asked(&dragon, "dragon"));
    }
}
