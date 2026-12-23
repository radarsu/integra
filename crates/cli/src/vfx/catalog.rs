//! `integra vfx catalog`: everything an effect's author can name, as JSON ([`assemble`]): the
//! library's effects (what each is, its params, what it uses and what uses it, its layers in
//! brief, its peak cost at each quality, its static findings), its textures and ramps, and the
//! format's own vocabulary (procedural sprites, emitter shapes and body shapes, directions, ribbon
//! sources, mesh and volume shapes, debris pieces and their deaths, eases, roles, qualities and
//! their budgets), each list taken from
//! `integra-vfx`, where the format reads it. With `--sheets`, pictures to pick from as well
//! ([`super::sheets`]).

use std::collections::BTreeMap;
use std::path::PathBuf;

use integra_vfx::{Budget, EffectId, Library, Named, Quality, Role};
use serde_json::{Value, json};

use super::library::Files;
use super::stage::{Plan, StageArgs};
use super::{Game, drawn, explain, finite, lint, round, sheets};

#[derive(clap::Args)]
pub struct CatalogArgs {
    /// The library (default: the game's).
    #[arg(long)]
    pub library: Option<PathBuf>,
    /// Also render pictures to pick from: a swatch of every ramp, a contact sheet of each
    /// flipbook's frames and of each mask's channels, and a thumbnail of every effect at its
    /// largest over the dark backdrop at `high` (software rendering: a minute or two).
    #[arg(long)]
    pub sheets: bool,
    /// Where the sheets go (default: /tmp/integra-vfx-catalog).
    #[arg(long, requires = "sheets")]
    pub out: Option<PathBuf>,
}

/// The game's presets an effect is costed at.
pub const PRESETS: [&str; 4] = ["low", "medium", "high", "max"];

fn named(list: &[Named]) -> Vec<Value> {
    list.iter().map(|(name, about)| json!({ "name": name, "about": about })).collect()
}

/// One effect of the catalog.
fn effect(library: &Library, id: EffectId, game: &Game) -> Result<Value, String> {
    let effect = library.effect(id);
    let plan = Plan::new(library, std::slice::from_ref(&effect.name), &StageArgs::defaults(), game, &PRESETS, &effect.name)?;
    // Its layers in brief: how many of each kind, and how much of it is each role's.
    let mut kinds: BTreeMap<&str, u32> = BTreeMap::new();
    let mut roles = [0f32; 3];
    for layer in &effect.layers {
        let draws = explain::what(library, layer);
        *kinds.entry(integra_vfx::KINDS.into_iter().find(|kind| draws.starts_with(kind)).unwrap_or("?")).or_default() += 1;
        for (share, role) in roles.iter_mut().zip(Role::ALL) {
            *share += layer.role.share(role);
        }
    }
    let role_layers: serde_json::Map<String, Value> = Role::ALL.into_iter().zip(roles).map(|(role, share)| (role.name().to_string(), json!(round(share as f64, 2)))).collect();
    let cost: serde_json::Map<String, Value> = drawn::drawn(library, &plan)
        .iter()
        .map(|at| {
            let mut peak = drawn::counts(&at.peak);
            peak.insert("materials".into(), json!(at.peak.materials));
            for (name, screens) in [("fill", at.peak.fill), ("surfaces", at.peak.surfaces), ("distortion", at.peak.distortion), ("march", at.peak.march)] {
                peak.insert(name.into(), json!(round(screens as f64, 2)));
            }
            // Milliseconds on the reference GPU at the preset's own picture (`integra_vfx::GpuModel`).
            peak.insert("ms".into(), json!(round(at.peak.ms(at.quality).total() as f64, 2)));
            peak.insert("over".into(), json!(at.peak.over(&Budget::of(at.quality))));
            (at.preset.clone(), Value::Object(peak))
        })
        .collect();
    let (warn, note) = lint::counts(&lint::rows(library, &[id]));
    Ok(json!({
        "name": effect.name,
        "about": effect.about,
        "part": effect.part,
        "duration": finite(effect.duration),
        "lasts": finite(integra_vfx::lasts(library, id)),
        "size": round(effect.size as f64, 3),
        "trails": effect.trails(),
        "simulates": effect.simulates(),
        "params": explain::params(effect),
        "uses": effect.uses,
        "used_by": explain::used_by(library, &effect.name),
        "layers": { "count": effect.layers.len(), "kinds": kinds, "roles": role_layers, "names": effect.layers.iter().map(|l| l.name.as_str()).collect::<Vec<_>>() },
        "cost": cost,
        "findings": { "warn": warn, "note": note },
    }))
}

/// The catalog of `library` (see the module docs), its effects costed at `game`'s presets.
pub fn assemble(library: &Library, game: &Game) -> Result<Value, String> {
    let effects: Vec<Value> = library.effects().map(|(id, _)| effect(library, id, game)).collect::<Result<_, _>>()?;
    let textures: Vec<Value> = library
        .textures
        .iter()
        .map(|texture| match texture.book.map(|book| library.books[book as usize]) {
            Some(book) => json!({
                "name": texture.name, "kind": if book.liquid { "liquid" } else { "flipbook" }, "about": texture.about, "use": "a `sprites` layer's `book`",
                "frames": book.frames, "cols": book.cols, "rows": book.rows, "fps": texture.fps, "loop": book.looped, "emissive": texture.emissive,
                "seconds": if texture.fps > 0.0 { json!(round((book.frames as f32 / texture.fps) as f64, 2)) } else { Value::Null },
                "files": texture.files,
            }),
            None => json!({
                "name": texture.name, "kind": "mask", "about": texture.about, "use": "a `material`'s `texture` (and its `distort`'s), one `channel` of it",
                "channels": texture.channels, "files": texture.files,
            }),
        })
        .collect();
    let ramps: Vec<Value> = library
        .ramps
        .iter()
        .zip(&library.ramp_stops)
        .zip(&library.ramp_about)
        .map(|(((name, row), stops), about)| {
            let brightest = row.iter().flat_map(|c| [c[0], c[1], c[2]]).fold(0.0, f32::max);
            let stops: Vec<Value> = stops.iter().map(|(at, colour)| json!([round(*at as f64, 3), colour.map(|c| round(c as f64, 3))])).collect();
            json!({ "name": name, "about": about, "stops": stops, "brightest": round(brightest as f64, 2) })
        })
        .collect();
    let qualities: Vec<Value> = Quality::ALL
        .into_iter()
        .map(|quality| {
            let keeps: serde_json::Map<String, Value> =
                Role::ALL.into_iter().map(|role| (role.name().to_string(), json!(round(quality.keeps(role) as f64, 2)))).collect();
            json!({ "name": quality.name(), "keeps": keeps, "budget": Budget::of(quality) })
        })
        .collect();
    let mesh_shapes: Vec<Value> =
        integra_vfx::MESH_SHAPES.iter().map(|((name, about), _, params)| json!({ "name": name, "about": about, "params": params.map(|p| round(p as f64, 3)) })).collect();
    Ok(json!({
        "effects": effects,
        "textures": textures,
        "ramps": ramps,
        "sprites": named(&integra_vfx::SPRITES),
        "emitter_shapes": named(&integra_vfx::EMITTER_SHAPES),
        "directions": named(&integra_vfx::DIRECTIONS),
        "simulation": {
            "about": "A sprite layer's `simulate`: its particles kept and stepped where the renderer simulates (the compute tier, at high and max), in closed form elsewhere. Not a gameplay layer's.",
            "step": integra_vfx::STEP,
            "most_in_pool": integra_vfx::MOST_IN_POOL,
            "most_in_frame": integra_vfx::MOST_IN_FRAME,
            "hits": named(&integra_vfx::HITS),
            "flows": named(&integra_vfx::FLOWS),
        },
        "ribbon_sources": named(&integra_vfx::RIBBON_SOURCES),
        "mesh_shapes": mesh_shapes,
        "volume_shapes": named(&integra_vfx::VOLUME_SHAPES),
        "marks": integra_vfx::MARKS.iter().map(|((name, about), _, color)| json!({ "name": name, "about": about, "color": color.map(|c| round(c as f64, 3)) })).collect::<Vec<_>>(),
        "debris": library.pieces.iter().map(|p| json!({
            "name": p.name, "about": p.about, "size": p.size.map(|s| round(s as f64, 3)), "triangles": p.triangles,
            "use": "a `debris` layer's `pieces`: a real mesh (a scan) 1 m across along its longest side, sized by the layer's `size`",
        })).collect::<Vec<_>>(),
        "body_shapes": named(&integra_vfx::BODY_SHAPES),
        "deaths": named(&integra_vfx::DEATHS),
        "layer_kinds": integra_vfx::KINDS,
        "eases": integra_vfx::EASES,
        "roles": Role::ALL.map(Role::name),
        "qualities": qualities,
        "expressions": {
            "about": "\"$name\" anywhere in a file is that param's value whole (a name, a colour, a curve); \"=...\" wherever a number is written is arithmetic over the params' numbers, the effect's own `size` and `duration`, and `pi`: + - * / ^ and brackets",
            "functions": integra_vfx::FUNCTIONS.iter().map(|(written, gives)| json!({ "name": written, "about": gives })).collect::<Vec<_>>(),
        },
        "about": {
            "effects[].cost": "its dearest moment at each of the game's presets (volumes, fog and decals played where the preset draws them, their stand-ins where not), played still (one that trails: flying at 30 m/s), from the camera `integra vfx preview` frames it with. Counts are exact; `fill`, `surfaces` and `march` are screens' worth and grow as the eye comes near. `over`: what is over one effect's budget (`qualities[].budget`)",
            "effects[].layers.roles": "its layers' role shares added up: how many layers' worth of it is for play, makes the effect itself, or is richness",
            "effects[].lasts": "seconds until the last of it is gone (its `duration` and what it spawned living on); null for one played as long as it is kept",
            "effects[].size": "metres it is authored at: whoever plays it scales it by the size it plays it for over this, and a `use` fits a part to the using effect's",
            "qualities[].keeps": "the share of each role's layers a quality draws (an emitter is thinned to it, the rest standing in; anything else is drawn whole or, at 0, not at all)",
            "textures[].about": "what it is a picture of, what it is for and what it goes wrong for, as its file says (the baker carries it from its recipe)",
            "textures[].kind": "`flipbook` (frames lit six ways, their hot gas's light, motion), `liquid` (frames of water: shaded by their normals, reflecting the sky and the sun, tinted by `color` where thick, foam over them, bending what is behind them; `param` 1: an opaque liquid in its `color`, such as blood) or `mask` (channels a material reads)",
            "textures[].emissive": "whether a flipbook's frames carry the light of hot gas: on one baked without (smoke alone) a `ramp` and a `glow` draw nothing",
            "ramps[].about": "what it colours, as `ramps.json` says",
            "ramps[].stops": "[position 0..1, linear RGB light]: HDR, above 1 is brighter than white",
        },
    }))
}

pub fn catalog(args: CatalogArgs, game: &Game) -> Result<Value, String> {
    let files = Files::read(args.library.as_deref().unwrap_or(&game.library))?;
    let (library, errors) = files.parse(&[]);
    let mut catalog = assemble(&library, game)?;
    catalog["library"] = json!(files.dir.display().to_string());
    // What does not read is not in it: `integra vfx check` says why.
    catalog["errors"] = json!(errors);
    if args.sheets {
        let out = args.out.unwrap_or_else(|| std::env::temp_dir().join("integra-vfx-catalog"));
        catalog["sheets"] = sheets::sheets(&files, &library, game, &out)?;
    }
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfx::library::{fixture, fixture_game};

    const PART: &str = r#"{ "about": "A part: sparks.", "part": true, "duration": 1, "size": 1,
        "params": { "count": { "default": 4, "about": "how many" }, "ramp": "fire" }, "layers": [
        { "name": "sparks", "role": { "identity": 1, "cosmetic": 3 }, "kind": "sprites", "sprite": "spark", "end": 0.25,
          "spawn": { "burst": "$count" }, "life": [0.5, 1], "size": 0.05, "alpha": [1, 0], "glow": 1,
          "trail": { "length": 0.2, "segments": 4, "material": { "texture": "noise", "channel": "fine", "ramp": "$ramp" } } } ] }"#;
    const BURST: &str = r#"{ "about": "A burst.", "duration": 2, "size": 2, "layers": [
        { "name": "light", "role": "gameplay", "kind": "light", "end": 0.5, "intensity": [4, 0], "radius": 6 },
        { "use": "shower", "name": "debris", "with": { "count": 8 } },
        { "name": "dust", "kind": "volume", "shape": "ball", "density": [1, 0] },
        { "name": "puffs", "kind": "sprites", "book": "puff_book", "without": "volumes", "end": 0.5, "spawn": { "burst": 3 },
          "life": 1, "alpha": [1, 0], "size_random": [0.8, 1.2], "spin": [0, 360] } ] }"#;

    #[test]
    fn the_catalog_lists_what_the_library_holds_and_what_the_format_reads() {
        let library = fixture(&[("shower", PART), ("burst", BURST)]);
        let catalog = assemble(&library, &fixture_game()).unwrap();
        let by_name = |list: &str, name: &str| catalog[list].as_array().unwrap().iter().find(|e| e["name"] == name).cloned().unwrap_or_else(|| panic!("no {name} in {list}"));

        // The effects: what each is, what it takes, who uses whom.
        let (burst, shower) = (by_name("effects", "burst"), by_name("effects", "shower"));
        assert_eq!((burst["part"].clone(), shower["part"].clone()), (json!(false), json!(true)));
        assert_eq!(burst["uses"], json!(["shower"]));
        assert_eq!(shower["used_by"], json!(["burst"]));
        assert_eq!(shower["params"][0], json!({ "name": "count", "default": 4, "about": "how many" }));
        assert_eq!(shower["params"][1]["default"], "fire");
        assert_eq!(burst["layers"]["kinds"], json!({ "light": 1, "sprites": 2, "volume": 1 }));
        assert_eq!(burst["layers"]["names"], json!(["light", "debris/sparks", "dust", "puffs"]));
        assert_eq!(burst["layers"]["roles"], json!({ "gameplay": 1.0, "identity": 2.25, "cosmetic": 0.75 }));
        assert_eq!((burst["duration"].clone(), burst["size"].clone()), (json!(2.0), json!(2.0)));

        // Its cost where volumes are drawn (the 8 sparks and the volume) and where its stand-in
        // is (the sparks and the 3 puffs, thinned as medium thins them).
        assert_eq!((burst["cost"]["max"]["soft"].clone(), burst["cost"]["max"]["volumes"].clone()), (json!(8), json!(1)));
        assert_eq!(burst["cost"]["medium"].get("volumes"), None);
        assert!((1..=11).contains(&burst["cost"]["medium"]["soft"].as_u64().unwrap()), "{}", burst["cost"]["medium"]);
        assert_eq!(burst["cost"]["high"]["over"], json!([]));
        assert!(burst["cost"]["max"]["points"].as_u64().unwrap() > 0, "the sparks' trails are ribbons");

        // The library's textures and ramps.
        assert_eq!(by_name("textures", "noise")["channels"], json!(["fbm", "fine"]));
        let book = by_name("textures", "puff_book");
        assert_eq!((book["kind"].clone(), book["frames"].clone(), book["loop"].clone()), (json!("flipbook"), json!(8), json!(true)));
        let fire = by_name("ramps", "fire");
        assert_eq!(fire["stops"].as_array().unwrap().len(), 3);
        assert_eq!(fire["stops"][2], json!([1.0, [6.0, 5.0, 3.0]]));
        assert_eq!(fire["brightest"], json!(6.0));
        // What each is for, as its file says.
        assert_eq!(fire["about"], "A wood fire: orange to a white-hot top.");
        assert_eq!(by_name("ramps", "white")["about"], "");
        assert_eq!(book["about"], "A puff of smoke, looping.");
        assert_eq!(by_name("textures", "noise")["about"], "");

        // The format's own names, each list as long as the one it reads.
        for (list, len) in [
            ("sprites", integra_vfx::SPRITES.len()),
            ("emitter_shapes", integra_vfx::EMITTER_SHAPES.len()),
            ("directions", integra_vfx::DIRECTIONS.len()),
            ("ribbon_sources", integra_vfx::RIBBON_SOURCES.len()),
            ("mesh_shapes", integra_vfx::MESH_SHAPES.len()),
            ("volume_shapes", integra_vfx::VOLUME_SHAPES.len()),
            ("marks", integra_vfx::MARKS.len()),
            ("body_shapes", integra_vfx::BODY_SHAPES.len()),
            ("deaths", integra_vfx::DEATHS.len()),
            ("eases", integra_vfx::EASES.len()),
            ("layer_kinds", integra_vfx::KINDS.len()),
            ("qualities", 4),
        ] {
            assert_eq!(catalog[list].as_array().unwrap().len(), len, "{list}");
        }
        assert_eq!(by_name("mesh_shapes", "band")["params"], json!([1.0, 0.8, 0.0, 0.0]));
        assert_eq!(by_name("qualities", "low")["keeps"], json!({ "gameplay": 1.0, "identity": 0.6, "cosmetic": 0.0 }));
        assert_eq!(by_name("qualities", "low")["budget"]["volumes"], json!(0));
        assert_eq!(catalog["expressions"]["functions"].as_array().unwrap().len(), integra_vfx::FUNCTIONS.len());
    }
}
