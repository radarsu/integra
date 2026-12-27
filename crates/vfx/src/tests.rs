use crate::*;

const RAMPS: &str = r#"{ "fire": [[0.0, [0, 0, 0]], [0.5, [2.0, 0.6, 0.1]], [1.0, [6, 5, 4]]] }"#;
const BOOK: &str = r#"{ "kind": "flipbook", "cols": 8, "rows": 8, "frames": 64, "fps": 30, "loop": true,
  "motion_scale": 0.05, "pivot": [0.5, 0.88], "layers": ["fire_loop.a.png", "fire_loop.b.png"] }"#;
const NOISE: &str = r#"{ "kind": "mask", "tile": true, "channels": ["fbm", "cells", "streaks", "fine"],
  "layers": ["noise.png"] }"#;
const FIREBALL: &str = r#"{
  "about": "A test fireball",
  "duration": 2.0,
  "layers": [
    { "name": "core", "role": "gameplay", "kind": "sprites", "book": "fire_loop", "ramp": "fire",
      "spawn": { "burst": 3 }, "life": 2.0, "size": 0.5, "glow": 3.0, "frames": 30 },
    { "name": "embers", "role": "cosmetic", "kind": "sprites", "sprite": "spark",
      "spawn": { "rate": 40 }, "life": [0.3, 0.6], "size": 0.03, "color": [1, 0.5, 0.1], "glow": 4,
      "velocity": { "speed": [1, 3], "direction": "up", "spread": 40 }, "gravity": [0, -4, 0], "stretch": 0.05 },
    { "name": "wake", "kind": "ribbon", "length": 0.4, "width": [0.6, 0.0],
      "material": { "texture": "noise", "channel": "streaks", "scroll": [-2, 0], "ramp": "fire", "intensity": 3 } },
    { "name": "shell", "kind": "mesh", "shape": "sphere", "scale": [0.8, 1.0],
      "material": { "texture": "noise", "channel": "fbm", "ramp": "fire", "rim": 2, "one_sided": true } },
    { "name": "light", "role": "gameplay", "kind": "light", "color": [1, 0.5, 0.2], "intensity": [6, 2], "radius": 8 }
  ]
}"#;

fn library() -> Library {
    Library::parse(&Sources {
        textures: vec![("fire_loop", BOOK.as_bytes()), ("noise", NOISE.as_bytes())],
        ramps: RAMPS.as_bytes(),
        effects: vec![("fireball", FIREBALL.as_bytes())],
        ..Default::default()
    })
    .unwrap()
}

fn played(age: f32, quality: Quality) -> Output {
    let library = library();
    let id = library.id("fireball").unwrap();
    let mut out = Output::default();
    let instance = Instance { velocity: [0.0, 0.0, 10.0], ..Instance::at(id, 7, age, [0.0, 1.0, 5.0], [0.0, 0.0, 1.0]) };
    play(&library, &instance, quality, &mut out);
    out
}

#[test]
fn every_name_is_resolved_and_a_flipbook_and_a_mask_are_laid_out_in_order() {
    let library = library();
    assert_eq!(library.layer_files(), vec!["fire_loop.a.png", "fire_loop.b.png", "noise.png"]);
    assert_eq!(library.books.len(), 1);
    assert_eq!(library.textures[1].layer, 2);
    assert_eq!(library.ramp("fire"), Ok(0));
}

#[test]
fn an_effect_at_an_age_is_its_layers_drawn() {
    let out = played(0.5, Quality::High);
    assert_eq!(out.sprites.len(), 3, "the core's burst");
    assert!(!out.particles.is_empty(), "embers");
    assert_eq!(out.ribbons().len(), 1);
    assert_eq!(out.meshes.len(), 1);
    assert_eq!(out.lights.len(), 1);
    assert_eq!(out.materials.len(), 2, "two materials, each once");
    assert!(out.sprites.iter().all(|s| s.frame > 0.0 && s.emissive > 0.0));
}

#[test]
fn the_same_instance_at_the_same_age_is_drawn_the_same() {
    let (a, b) = (played(0.7, Quality::High), played(0.7, Quality::High));
    assert_eq!(a.particles, b.particles);
    assert_eq!(a.sprites, b.sprites);
}

#[test]
fn the_lowest_quality_leaves_out_what_is_cosmetic_and_keeps_what_is_for_play() {
    let low = played(0.5, Quality::Low);
    assert!(low.particles.is_empty(), "embers are cosmetic");
    assert_eq!(low.lights.len(), 1, "the light is for play");
    let medium = played(0.5, Quality::Medium);
    let high = played(0.5, Quality::High);
    assert!(medium.particles.len() < high.particles.len() && !medium.particles.is_empty());
}

#[test]
fn nothing_is_drawn_before_it_starts_or_once_it_has_died() {
    let library = library();
    let early = played(-0.1, Quality::High);
    assert!(early.sprites.is_empty() && early.particles.is_empty());
    let late = played(lasts(&library, library.id("fireball").unwrap()) + 0.1, Quality::High);
    assert!(late.sprites.is_empty() && late.particles.is_empty() && late.lights.is_empty());
}

#[test]
fn a_misspelt_field_or_an_unknown_name_is_an_error_naming_the_effect() {
    let typo = FIREBALL.replace("\"glow\": 3.0", "\"glwo\": 3.0");
    let unknown = FIREBALL.replace("\"book\": \"fire_loop\"", "\"book\": \"fire_lop\"");
    for bad in [typo, unknown] {
        let error = Library::parse(&Sources {
            textures: vec![("fire_loop", BOOK.as_bytes()), ("noise", NOISE.as_bytes())],
            ramps: RAMPS.as_bytes(),
            effects: vec![("fireball", bad.as_bytes())],
            ..Default::default()
        })
        .err()
        .expect("refused");
        assert!(error.contains("fireball") && error.contains("core"), "{error}");
    }
}

#[test]
fn curves_run_through_their_keys() {
    let even = Curve::Even(vec![0.0, 1.0, 0.0]);
    assert_eq!(even.at(0.25), 0.5);
    let keys = Curve::Keys(vec![(0.2, 1.0), (0.6, 3.0)]);
    assert_eq!(keys.at(0.0), 1.0);
    assert_eq!(keys.at(0.4), 2.0);
    assert_eq!(keys.at(1.0), 3.0);
}

const HEAT: &str = r#"{
  "duration": 1.0,
  "layers": [
    { "name": "haze", "kind": "sprites", "book": "fire_loop", "distort": 0.04,
      "spawn": { "rate": 20 }, "life": 0.8, "size": 0.6, "velocity": { "speed": 1, "direction": "up" } },
    { "name": "front", "kind": "mesh", "shape": "band", "distort": 0.05, "scale": [0.5, 3.0],
      "material": { "texture": "noise", "channel": "fbm", "edge": 1.0 } }
  ]
}"#;

fn parse_effect(name: &str, json: &str) -> Result<Library, String> {
    Library::parse(&Sources {
        textures: vec![("fire_loop", BOOK.as_bytes()), ("noise", NOISE.as_bytes())],
        ramps: RAMPS.as_bytes(),
        effects: vec![(name, json.as_bytes())],
        ..Default::default()
    })
}

/// Water refracts on its own: every sprite of a liquid book is drawn and beside it a distorting copy of
/// it (at the default strength, or its layer's `distort`), and a layer's `distort` leaves it shown.
#[test]
fn water_draws_each_sprite_with_its_refraction_beside_it() {
    let water = BOOK.replace(r#""kind": "flipbook","#, r#""kind": "liquid","#);
    let splash = |distort: &str| {
        format!(
            r#"{{ "duration": 1, "layers": [ {{ "name": "splash", "role": "gameplay", "kind": "sprites", "book": "fire_loop",
            {distort} "spawn": {{ "burst": 2 }}, "life": 1, "size": 0.5, "lit": 1, "color": [0.1, 0.3, 0.4] }} ] }}"#
        )
    };
    for (written, strength) in [("", crate::eval::WATER_BEND), (r#""distort": 0.07,"#, 0.07)] {
        let json = splash(written);
        let library = Library::parse(&Sources { textures: vec![("fire_loop", water.as_bytes())], ramps: RAMPS.as_bytes(), effects: vec![("splash", json.as_bytes())], debris: Vec::new() }).unwrap();
        let mut out = Output::default();
        out.compact = true;
        play(&library, &Instance::at(library.id("splash").unwrap(), 3, 0.3, [0.0; 3], [0.0, 0.0, 1.0]), Quality::High, &mut out);
        let bent = |s: &&integra_render::VfxSprite| s.book & integra_render::VfxSprite::DISTORT != 0;
        assert!(out.emitters.is_empty(), "water is not handed over as a record");
        assert_eq!((out.sprites.len(), out.sprites.iter().filter(bent).count()), (4, 2), "{written}");
        assert!(out.sprites.iter().filter(bent).all(|s| (s.emissive - strength).abs() < 1e-6), "{written}");
    }
}

/// A liquid book's `param` is how dense its liquid is: handed to the renderer with each sprite, bending
/// what is behind it as much less, and not at all once it hides it.
#[test]
fn a_dense_liquid_hides_what_water_would_bend() {
    let water = BOOK.replace(r#""kind": "flipbook","#, r#""kind": "liquid","#);
    for (param, bends) in [(0.25, 0.75 * crate::eval::WATER_BEND), (1.0, 0.0)] {
        let json = format!(
            r#"{{ "duration": 1, "layers": [ {{ "name": "spurt", "role": "gameplay", "kind": "sprites", "book": "fire_loop",
            "param": {param}, "spawn": {{ "burst": 2 }}, "life": 1, "size": 0.5, "lit": 1, "color": [0.1, 0.004, 0.004] }} ] }}"#
        );
        let sources = Sources { textures: vec![("fire_loop", water.as_bytes())], ramps: RAMPS.as_bytes(), effects: vec![("spurt", json.as_bytes())], debris: Vec::new() };
        let library = Library::parse(&sources).unwrap();
        let spurt = library.id("spurt").unwrap();
        assert!(lint(&library, spurt).iter().all(|f| f.code != "ignored-field"), "it does something");
        let mut out = Output::default();
        play(&library, &Instance::at(spurt, 3, 0.3, [0.0; 3], [0.0, 0.0, 1.0]), Quality::High, &mut out);
        let (bent, shown): (Vec<&integra_render::VfxSprite>, Vec<&integra_render::VfxSprite>) = out.sprites.iter().partition(|s| s.book & integra_render::VfxSprite::DISTORT != 0);
        assert_eq!((shown.len(), bent.len()), (2, if bends > 0.0 { 2 } else { 0 }), "{param}");
        assert!(shown.iter().all(|s| s.emissive == param), "{param}");
        assert!(bent.iter().all(|s| (s.emissive - bends).abs() < 1e-6), "{param}");
    }
}

#[test]
fn a_distortion_layer_bends_with_its_strength_and_needs_no_ramp() {
    let library = parse_effect("heat", HEAT).unwrap();
    let mut out = Output::default();
    play(&library, &Instance::at(library.id("heat").unwrap(), 3, 0.5, [0.0; 3], [0.0, 0.0, 1.0]), Quality::High, &mut out);
    assert!(!out.sprites.is_empty());
    assert!(
        out.sprites.iter().all(|s| s.book & integra_render::VfxSprite::DISTORT != 0 && s.emissive == 0.04),
        "the haze's sprites distort by its strength"
    );
    assert_eq!(out.meshes.len(), 1);
    let material = out.materials[out.meshes[0].material as usize];
    assert!(material.flags() & integra_render::VfxMaterial::DISTORT != 0 && material.look[1] == 0.05, "{material:?}");
    // A procedural sprite cannot distort, and a material that does not distort needs a ramp.
    let procedural = HEAT.replace(r#""book": "fire_loop""#, r#""sprite": "puff""#);
    let unramped = HEAT.replace(r#""distort": 0.05, "#, "");
    for (bad, says) in [(procedural, "book"), (unramped, "ramp")] {
        let error = parse_effect("heat", &bad).err().expect("refused");
        assert!(error.contains("heat") && error.contains(says), "{error}");
    }
}

#[test]
fn the_significance_budget_thins_what_is_not_for_play_and_never_what_is() {
    let library = library();
    let id = library.id("fireball").unwrap();
    let mut out = Output::default();
    let instance = Instance { keep: 0.0, velocity: [0.0, 0.0, 10.0], ..Instance::at(id, 7, 0.5, [0.0, 1.0, 5.0], [0.0, 0.0, 1.0]) };
    play(&library, &instance, Quality::High, &mut out);
    assert_eq!(out.sprites.len(), 3, "the core is for play: whole");
    assert_eq!(out.lights.len(), 1, "so is the light");
    assert!(out.particles.is_empty() && out.meshes.is_empty(), "the rest is left out");
}

#[test]
fn an_effect_let_go_stops_where_it_was_and_what_it_spawned_lives_on() {
    let library = library();
    let id = library.id("fireball").unwrap();
    let flying = |age: f32, until: f32| {
        let mut out = Output::default();
        // Flying along +z at 10 m/s from z = 0, let go (still) from `until` on.
        let at = [0.0, 1.0, 10.0 * age.min(until)];
        let instance = Instance { velocity: [0.0, 0.0, 10.0], until, ..Instance::at(id, 7, age, at, [0.0, 0.0, 1.0]) };
        play(&library, &instance, Quality::High, &mut out);
        out
    };
    let (playing, let_go) = (flying(0.5, f32::INFINITY), flying(0.5, 0.4));
    assert!(!playing.meshes.is_empty() && let_go.meshes.is_empty(), "its shell goes with it");
    assert!(let_go.lights.is_empty(), "and its light");
    // What it spawned before it was let go lives on.
    let before = flying(0.4, f32::INFINITY);
    let lives = before.particles.iter().filter(|p| let_go.particles.iter().any(|q| q.seed == p.seed)).count();
    assert!(lives > 0, "embers spawned before live on");
    let moved_with = |out: &Output| out.particles.iter().map(|p| p.center[2]).fold(f32::MIN, f32::max);
    assert!(moved_with(&let_go) < 4.6, "nothing new is spawned past where it stopped");
}

#[test]
fn what_an_effect_costs_is_counted_and_its_fill_grows_as_the_eye_comes_near() {
    let library = library();
    let id = library.id("fireball").unwrap();
    let mut out = Output::default();
    play(&library, &Instance::at(id, 7, 0.5, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]), Quality::High, &mut out);
    let camera = |distance: f32| integra_render::Camera {
        eye: [0.0, 1.0, distance],
        target: [0.0, 1.0, 0.0],
        fov_y: 1.0,
        near: 0.1,
        far: 100.0,
        up: integra_render::Camera::UP,
    };
    let (far, near) = (measure(&out, &camera(30.0), 1.6), measure(&out, &camera(3.0), 1.6));
    assert_eq!(far.sprites, 3);
    assert_eq!((far.ribbons, far.meshes, far.lights), (1, 1, 1));
    assert!(near.fill > far.fill * 10.0, "{} vs {}", near.fill, far.fill);
    assert!(Budget::of(Quality::Low).soft < Budget::of(Quality::Max).soft);
    let curve = bake(&library, id, Quality::High, Draws { volumes: true, fog: true, decals: true, simulated: false });
    let most = curve.most.all();
    assert!(most.soft() >= 3 && curve.reach > 0.5, "{curve:?}");
    assert!(most.lights == 1 && most.fill > 0.0, "{curve:?}");
}

const SMOKE_SCREEN: &str = r#"{
  "duration": 4.0,
  "layers": [
    { "name": "screen", "kind": "fog", "offset": [0, 1, 2], "radius": [2.0, 5.0], "density": [0.0, 0.8, 0.0],
      "albedo": [0.4, 0.4, 0.45], "emission": [2.0, 0.6, 0.1], "glow": [1.0, 0.0], "noise": 0.7 }
  ]
}"#;

#[test]
fn a_fog_layer_fills_the_air_by_its_curves_over_its_window() {
    let library = parse_effect("screen", SMOKE_SCREEN).unwrap();
    let id = library.id("screen").unwrap();
    let at = |age: f32| {
        let mut out = Output::default();
        out.draws_fog = true;
        play(&library, &Instance::at(id, 1, age, [10.0, 0.0, 0.0], [0.0, 0.0, 1.0]), Quality::High, &mut out);
        out.fog
    };
    let middle = at(2.0);
    assert_eq!(middle.len(), 1);
    let b = middle[0];
    assert_eq!(b.centre, [10.0, 1.0, 2.0], "at its place in the effect's frame");
    assert!((b.radius - 3.5).abs() < 1e-4 && (b.density - 0.8).abs() < 1e-4, "{b:?}");
    assert!((b.emission[0] - 1.0).abs() < 1e-4 && b.noise == 0.7 && b.albedo == [0.4, 0.4, 0.45], "{b:?}");
    let ribbons = Output::default();
    assert!(ribbons.vfx(&[]).fog.is_empty());
    assert!(at(-1.0).is_empty() && at(5.0).is_empty(), "nothing outside its window");
    let typo = SMOKE_SCREEN.replace("\"noise\"", "\"nosie\"");
    assert!(parse_effect("screen", &typo).err().is_some_and(|e| e.contains("screen")));
}

/// A flipbook emitter with a rate, a burst, a cap and every motion, played compact (records for
/// the renderer) and not: the records expanded are the sprites, and two instances of it share its
/// curves' row.
#[test]
fn a_flipbook_emitter_handed_over_as_a_record_expands_to_its_sprites() {
    const SMOKE: &str = r#"{
      "duration": 3.0,
      "layers": [
        { "name": "smoke", "role": "identity", "kind": "sprites", "book": "fire_loop", "ramp": "fire",
          "spawn": { "burst": 12, "rate": 90, "most": 30 }, "life": [0.6, 1.4], "size": [0.2, 0.6],
          "alpha": [0.0, 0.8, 0.0], "glow": [2, 0], "erosion": [0, 0.7], "spin": [0, 170], "frames": "life",
          "shape": { "kind": "sphere", "radius": 0.3 }, "velocity": { "speed": [0.5, 1.5], "direction": "up", "spread": 30 },
          "gravity": [0, 1, 0], "drag": 1.2, "turbulence": [0.2, 1.5], "orbit": 34, "color": [[0.5, 0.5, 0.5], [0.2, 0.2, 0.2]] }
      ]
    }"#;
    let library = Library::parse(&Sources {
        textures: vec![("fire_loop", BOOK.as_bytes())],
        ramps: RAMPS.as_bytes(),
        effects: vec![("smoke", SMOKE.as_bytes())],
        ..Default::default()
    })
    .unwrap();
    let id = library.id("smoke").unwrap();
    let play_all = |compact: bool| {
        let mut out = Output::default();
        out.compact = compact;
        for (seed, at) in [(3, [0.0, 1.0, 0.0]), (4, [2.0, 1.0, 0.0])] {
            let instance =
                Instance { velocity: [1.0, 0.0, 0.0], keep: 0.8, ..Instance::at(id, seed, 1.9, at, [0.0, 0.0, 1.0]) };
            play(&library, &instance, Quality::Medium, &mut out);
        }
        out
    };
    let (records, sprites) = (play_all(true), play_all(false));
    assert!(records.sprites.is_empty() && records.emitters.len() == 2);
    assert_eq!(records.rows.len(), 1, "one row of curves for both");
    let mut expanded = Vec::new();
    for e in &records.emitters {
        e.expand(&records.rows, &mut expanded);
    }
    assert_eq!(expanded, sprites.sprites);
    // The cap: at most 30 an instance, the newest.
    let mut one = Vec::new();
    records.emitters[0].expand(&records.rows, &mut one);
    assert!(one.len() <= 30 && one.len() > 20, "{} drawn", one.len());
    assert_eq!(records.vfx(&[]).emitters.len(), 2);
}


// ---- Effect language v2 ----

/// A library of `effects` (name, file) over the test textures and ramps.
fn parse_effects(effects: &[(&str, &str)]) -> Result<Library, String> {
    Library::parse(&Sources {
        textures: vec![("fire_loop", BOOK.as_bytes()), ("noise", NOISE.as_bytes())],
        ramps: RAMPS.as_bytes(),
        effects: effects.iter().map(|(name, json)| (*name, json.as_bytes())).collect(),
        ..Default::default()
    })
}

/// `name` of `library` played still at the origin facing +z.
fn play_at(library: &Library, name: &str, age: f32, quality: Quality, set: impl FnOnce(&mut Instance, &mut Output)) -> Output {
    let mut out = Output::default();
    let mut instance = Instance::at(library.id(name).unwrap(), 5, age, [0.0; 3], [0.0, 0.0, 1.0]);
    set(&mut instance, &mut out);
    play(library, &instance, quality, &mut out);
    out
}

fn layer<'a>(library: &'a Library, effect: &str, name: &str) -> &'a Layer {
    let effect = library.effect(library.id(effect).unwrap());
    effect.layers.iter().find(|l| l.name == name).unwrap_or_else(|| panic!("no layer `{name}` in {:?}", effect.layers.iter().map(|l| &l.name).collect::<Vec<_>>()))
}

fn near(a: [f32; 3], b: [f32; 3], within: f32) -> bool {
    integra_math::vec::distance(a, b) <= within
}

const SHOWER: &str = r##"{
  "about": "A part: sparks.",
  "part": true,
  "duration": 0.5,
  "size": 2,
  "params": {
    "count": { "default": 10, "about": "how many sparks" },
    "color": "#ff8000",
    "glow": [4, 0]
  },
  "layers": [
    { "name": "sparks", "role": { "gameplay": 1, "cosmetic": 3 }, "kind": "sprites", "sprite": "spark", "end": 0.1,
      "offset": [0, 1, 0], "spawn": { "burst": "=count * 2" }, "life": 1, "size": "=size / 20", "color": "$color",
      "glow": "$glow", "velocity": { "speed": [1, "=duration * 4"] } },
    { "name": "ring", "kind": "mesh", "shape": "disc", "start": 0.1, "scale": [1, 2],
      "material": { "texture": "noise", "ramp": "fire" } },
    { "name": "lamp", "role": "gameplay", "kind": "light", "intensity": { "keys": [[0, 4], [1, 0]] }, "radius": 5 }
  ]
}"##;

const HOST: &str = r##"{
  "duration": 2,
  "size": 6,
  "params": { "heat": 2 },
  "layers": [
    { "use": "shower", "with": { "count": "=heat * 3", "color": "2000K" }, "start": 0.5, "offset": [1, 0, 0] },
    { "use": "shower", "name": "late", "start": 1.8, "scale": 0.5, "intensity": 0.5, "role": "cosmetic", "at_least": "medium",
      "end": 1.9 },
    { "name": "own", "role": "gameplay", "kind": "light", "intensity": 1, "radius": 1 }
  ]
}"##;

#[test]
fn params_are_put_where_the_file_names_them_and_arithmetic_is_worked_out() {
    let library = parse_effects(&[("shower", SHOWER)]).unwrap();
    let effect = library.effect(library.id("shower").unwrap());
    assert!(effect.part && effect.uses.is_empty());
    let names: Vec<&str> = effect.params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["color", "count", "glow"]);
    assert_eq!(effect.params[1].about, "how many sparks");
    assert_eq!(effect.params[1].default, serde_json::json!(10));
    // What is played and printed: nothing left to work out.
    let sparks = &effect.flat["layers"][0];
    assert_eq!(sparks["spawn"]["burst"], serde_json::json!(20), "a whole result is an integer: a count");
    assert_eq!(sparks["size"], serde_json::json!(0.1), "the effect's own size");
    assert_eq!(sparks["velocity"]["speed"], serde_json::json!([1, 2]), "the effect's own duration");
    assert_eq!(sparks["color"], serde_json::json!("#ff8000"));
    assert_eq!(sparks["glow"], serde_json::json!([4, 0]), "a param's value whole: a curve");
    assert!(effect.flat.get("params").is_none());
    let What::Sprites(e) = &layer(&library, "shower", "sparks").what else { panic!() };
    assert_eq!(e.burst, 20);
    assert!((e.color.at(0.5)[1] - 0.2158).abs() < 1e-3, "sRGB #ff8000 is linear {:?}", e.color.at(0.5));
}

#[test]
fn a_colour_param_takes_a_gain_where_it_is_named() {
    let shaded = |default: &str| {
        let file = format!(
            r##"{{ "part": true, "size": 1, "duration": 1, "params": {{ "color": {default} }}, "layers": [
                {{ "name": "it", "kind": "sprites", "sprite": "spark", "spawn": {{ "burst": 1 }}, "life": 0.5, "size": 0.1, "color": "$color*0.5" }} ] }}"##
        );
        parse_effects(&[("dim", file.as_str())]).map(|library| {
            let What::Sprites(e) = &layer(&library, "dim", "it").what else { panic!() };
            e.color.at(0.0)
        })
    };
    assert_eq!(shaded("[1, 0.5, 0.25]").unwrap(), [0.5, 0.25, 0.125]);
    assert_eq!(shaded(r##""#fff*4""##).unwrap(), [2.0; 3], "over the gain it has");
    let error = shaded("3").err().expect("a number is no colour").to_string();
    assert!(error.contains("only a colour takes a gain"), "{error}");
}

#[test]
fn a_use_lays_the_used_effects_layers_in_fitted_moved_and_capped() {
    let library = parse_effects(&[("shower", SHOWER), ("host", HOST)]).unwrap();
    let host = library.effect(library.id("host").unwrap());
    assert_eq!(host.uses, ["shower"]);
    let names: Vec<&str> = host.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["shower/sparks", "shower/ring", "shower/lamp", "late/sparks", "late/lamp", "own"], "the ring would start as the late use ends: left out");
    // Fitted to the host's size (6 over the part's 2), started with the use, moved by it.
    let sparks = layer(&library, "host", "shower/sparks");
    assert_eq!((sparks.start, sparks.end), (0.5, 0.6));
    assert_eq!(sparks.offset, [1.0, 3.0, 0.0], "its own offset scaled, then moved");
    assert_eq!(sparks.scale, 3.0);
    let What::Sprites(e) = &sparks.what else { panic!() };
    assert_eq!(e.burst, 12, "`with` is worked out in the host's scope: heat * 3 sparks, twice");
    assert_eq!(e.color.at(0.0), blackbody(2000.0));
    // A layer with no end ends at the part's duration, from where the use starts.
    let ring = layer(&library, "host", "shower/ring");
    assert_eq!((ring.start, ring.end), (0.6, 1.0));
    // A mesh's scale and a light's intensity are curves: sized and dimmed through them.
    let What::Mesh(m) = &ring.what else { panic!() };
    assert_eq!((ring.scale, m.scale.at(0.0), m.scale.at(1.0)), (1.0, 3.0, 6.0));
    let late = layer(&library, "host", "late/lamp");
    let What::Light(l) = &late.what else { panic!() };
    assert_eq!((l.intensity.at(0.0), late.intensity), (2.0, 1.0));
    assert_eq!((late.start, late.end), (1.8, 1.9), "the use's `end` caps its windows");
    // A plain scale, an intensity, a role no higher than the use's, and its gate.
    let late = layer(&library, "host", "late/sparks");
    assert_eq!((late.scale, late.intensity), (0.5, 0.5));
    assert_eq!(late.role, Roles::of(Role::Cosmetic));
    assert_eq!(late.at_least, Some(Quality::Medium));
    assert_eq!(layer(&library, "host", "late/lamp").role, Roles::of(Role::Cosmetic));
    assert_eq!(layer(&library, "host", "shower/sparks").role, Roles { gameplay: 0.25, identity: 0.0, cosmetic: 0.75 });
    assert_eq!(host.flat["layers"].as_array().unwrap().len(), 6, "the worked-out file is what is played");
    assert!(host.flat["layers"][0].get("use").is_none());
}

#[test]
fn uses_nest_gates_narrow_and_a_cycle_is_an_error() {
    let outer = r#"{ "duration": 3, "size": 12, "layers": [
        { "use": "host", "name": "twice", "start": 1, "below": "max", "without": "volumes", "size": 3 } ] }"#;
    let library = parse_effects(&[("shower", SHOWER), ("host", HOST), ("outer", outer)]).unwrap();
    let effect = library.effect(library.id("outer").unwrap());
    assert_eq!(effect.uses, ["host", "shower"]);
    let sparks = layer(&library, "outer", "twice/shower/sparks");
    assert_eq!(sparks.start, 1.5);
    assert_eq!(sparks.scale, 1.5, "3 m over the host's 6, times the host's own fitting (3)");
    assert_eq!(sparks.offset, [0.5, 1.5, 0.0]);
    assert_eq!((sparks.at_least, sparks.below), (None, Some(Quality::Max)));
    assert_eq!(sparks.without, Some(Without::Volumes));
    let late = layer(&library, "outer", "twice/late/sparks");
    assert_eq!((late.at_least, late.below), (Some(Quality::Medium), Some(Quality::Max)));
    // A use that leaves a layer no quality leaves it out.
    let narrow = outer.replace(r#""below": "max""#, r#""below": "medium""#);
    let library = parse_effects(&[("shower", SHOWER), ("host", HOST), ("outer", &narrow)]).unwrap();
    let names: Vec<&str> = library.effect(library.id("outer").unwrap()).layers.iter().map(|l| l.name.as_str()).collect();
    assert!(!names.iter().any(|n| n.starts_with("twice/late")) && names.contains(&"twice/shower/ring"), "{names:?}");
    // An effect that comes back to itself.
    let a = r#"{ "layers": [ { "use": "b" } ] }"#;
    let b = r#"{ "layers": [ { "use": "a" } ] }"#;
    let error = parse_effects(&[("a", a), ("b", b)]).err().unwrap();
    assert!(error.contains("vfx effect `a`") && error.contains("uses itself") && error.contains("a → b → a"), "{error}");
}

/// A client that fetches effect files as they are wanted: an effect is added once its file and
/// those it uses are had, played exactly as one the library read whole, taken out when no longer
/// wanted, and put back in its own place.
#[test]
fn an_effect_is_added_once_its_files_are_had_and_taken_out_in_its_own_place() {
    let whole = parse_effects(&[("shower", SHOWER), ("host", HOST)]).unwrap();
    let mut library = parse_effects(&[]).unwrap();
    assert_eq!(library.effects().count(), 0);
    let file = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
    let (shower, host) = (file(SHOWER), file(HOST));
    // What its file names before the shower's has come (the colour it hands on is no effect's: the
    // reader leaves it out).
    assert_eq!(uses_of(&host), ["shower", "2000K"]);
    assert!(uses_of(&shower).is_empty());

    let alone = std::collections::BTreeMap::from([("host", host.clone())]);
    let error = library.add("host", &alone).unwrap_err();
    assert!(error.starts_with("vfx effect `host`: ") && error.contains("shower"), "not until the files it uses are had: {error}");
    assert!(library.id("host").is_none());

    let files = std::collections::BTreeMap::from([("host", host), ("shower", shower)]);
    let id = library.add("host", &files).unwrap();
    assert_eq!(library.id("host"), Some(id));
    assert_eq!(library.effect(id).flat, whole.effect(whole.id("host").unwrap()).flat, "as the library read whole has it");
    assert_eq!(layers_of(&library, id), layers_of(&whole, whole.id("host").unwrap()));
    assert_eq!(library.add("host", &files), Ok(id), "held already: the same");
    let shower = library.add("shower", &files).unwrap();
    assert_ne!(shower, id);

    library.remove(id);
    assert!(library.id("host").is_none() && library.get(id).is_none());
    assert_eq!(library.effects().map(|(e, _)| e).collect::<Vec<_>>(), [shower]);
    assert_eq!(library.add("host", &files), Ok(id), "added again, in its own place");
    assert_eq!(library.effects().count(), 2);

    // A use named by a param, and a name a use hands on: what may be used, never one too few.
    let handing = r#"{ "params": { "part": { "default": "spark" } }, "layers": [
        { "use": "$part" }, { "use": "host", "with": { "lamp": "lantern", "heat": 2 } } ] }"#;
    assert_eq!(uses_of(&file(handing)), ["spark", "host", "lantern"]);
}

#[test]
fn what_is_wrong_names_the_effect_and_the_layer_and_says_what_was_meant() {
    let wrong = |effects: &[(&str, &str)]| parse_effects(effects).err().expect("refused");
    let host = |from: &str, to: &str| HOST.replace(from, to);
    for (file, says) in [
        (host(r#""use": "shower", "with""#, r#""use": "showr", "with""#), "layer `showr` uses `showr`: no effect `showr`: did you mean `shower`?"),
        (host(r#""count": "=heat * 3""#, r#""cuont": 3"#), "layer `shower` uses `shower`: no param of `shower` `cuont`: did you mean `count`?"),
        (host(r#""=heat * 3""#, r#""=haet * 3""#), "layer `shower`: no param `haet`: did you mean `heat`?"),
        (host(r#""start": 0.5"#, r#""strat": 0.5"#), "layer `shower`: no field of a `use` `strat`: did you mean `start`?"),
        (host(r#""scale": 0.5"#, r#""scale": 0.5, "size": 2"#), "layer `late`: a `use` is fitted by `size` (metres) or by `scale`"),
        (host(r#""role": "cosmetic""#, r#""role": "cosmetc""#), "layer `late`: no role `cosmetc`: did you mean `cosmetic`?"),
        (host(r#""at_least": "medium""#, r#""at_least": "mediun""#), "layer `late`: `at_least`: no quality `mediun`: did you mean `medium`?"),
        (host(r#""params": { "heat": 2 }"#, r#""parms": { "heat": 2 }"#), "no field `parms`: did you mean `params`?"),
    ] {
        let error = wrong(&[("shower", SHOWER), ("host", &file)]);
        assert!(error.starts_with("vfx effect `host`: ") && error.contains(says), "{error}\n  should say: {says}");
    }
    // In a used effect: the use and the layer are both named.
    let broken = SHOWER.replace(r#""sprite": "spark""#, r#""sprite": "sparc""#);
    let error = wrong(&[("shower", &broken), ("host", HOST)]);
    assert!(error.contains("vfx effect `host`: layer `shower/sparks`: no sprite `sparc`: did you mean `spark`?"), "{error}");
    for (from, to, says) in [
        (r#""glow": 3.0"#, r#""glwo": 3.0"#, "layer `core`: no field `glwo`: did you mean `glow`?"),
        (r#""role": "gameplay", "kind": "sprites""#, r#""rol": "gameplay", "kind": "sprites""#, "layer `core`: no field `rol`: did you mean `role`?"),
        (r#""ramp": "fire", "intensity": 3"#, r#""rmap": "fire", "intensity": 3"#, "layer `wake`: no field `rmap`: did you mean `ramp`?"),
        (r#""ramp": "fire", "intensity": 3"#, r#""ramp": "fier", "intensity": 3"#, "layer `wake`: no ramp `fier`: did you mean `fire`?"),
        (r#""channel": "streaks""#, r#""channel": "streak""#, "layer `wake`: no channel of texture `noise` `streak`: did you mean `streaks`?"),
        (r#""texture": "noise", "channel": "fbm""#, r#""texture": "nose", "channel": "fbm""#, "layer `shell`: no vfx texture `nose`: did you mean `noise`?"),
        (r#""shape": "sphere""#, r#""shape": "spere""#, "layer `shell`: no mesh shape `spere`: did you mean `sphere`?"),
        (r#""direction": "up""#, r#""direction": "upp""#, "layer `embers`: no direction `upp`: did you mean `up`?"),
        (r#""kind": "light""#, r#""kind": "lihgt""#, "layer `light`: no kind `lihgt`: did you mean `light`?"),
        (r#""scale": [0.8, 1.0]"#, r#""scale": { "ease": "out_cubik", "from": 0, "to": 1 }"#, "no ease `out_cubik`: did you mean `out_cubic`?"),
        (r#""kind": "ribbon""#, r#""kind": "ribbon", "source": "arcs""#, "layer `wake`: no ribbon source `arcs`: did you mean `arc`?"),
        (r#""color": [1, 0.5, 0.2]"#, r##""color": "#ff80""##, "layer `light`: colour `#ff80`: write [r, g, b]"),
        (r#""name": "wake", "kind": "ribbon""#, r#""kind": "ribon""#, "layer `#3`: no kind `ribon`: did you mean `ribbon`?"),
    ] {
        let error = wrong(&[("fireball", &FIREBALL.replace(from, to))]);
        assert!(FIREBALL.contains(from), "{from}");
        assert!(error.starts_with("vfx effect `fireball`: ") && error.contains(says), "{error}\n  should say: {says}");
    }
}

#[test]
fn a_tool_is_told_everything_wrong_and_given_the_effects_that_read() {
    let broken = FIREBALL.replace("\"glow\": 3.0", "\"glwo\": 3.0");
    let (library, errors) = Library::parse_all(&Sources {
        textures: vec![("fire_loop", BOOK.as_bytes()), ("noise", NOISE.as_bytes())],
        ramps: RAMPS.as_bytes(),
        effects: vec![("broken", broken.as_bytes()), ("fireball", FIREBALL.as_bytes()), ("json", b"{ not json"), ("user", br#"{ "layers": [ { "use": "broken" } ] }"#)],
        ..Default::default()
    });
    assert_eq!(library.effects().count(), 1);
    assert!(library.id("fireball").is_some() && library.id("broken").is_none());
    assert_eq!(errors.len(), 3, "{errors:?}");
    assert!(errors.iter().any(|e| e.starts_with("vfx effect `broken`: layer `core`")));
    assert!(errors.iter().any(|e| e.starts_with("vfx effect `json`: ")));
    assert!(errors.iter().any(|e| e.starts_with("vfx effect `user`: layer `broken/core`: no field `glwo`: did you mean `glow`?")), "{errors:?}");
}

const SHARES: &str = r#"{
  "duration": 4,
  "layers": [
    { "name": "many", "role": { "gameplay": 1, "identity": 2, "cosmetic": 6 }, "kind": "sprites", "sprite": "puff",
      "end": 0.1, "spawn": { "burst": 90 }, "life": 4, "size": 0.1, "alpha": 0.5 },
    { "name": "smoke", "role": { "identity": 3, "cosmetic": 2 }, "kind": "sprites", "book": "fire_loop", "ramp": "fire",
      "spawn": { "burst": 10, "rate": 30 }, "life": 1 },
    { "name": "band", "role": { "identity": 1, "cosmetic": 3 }, "kind": "ribbon", "source": "line", "length": 2,
      "material": { "texture": "noise", "ramp": "fire" } },
    { "name": "shell", "role": "cosmetic", "kind": "mesh", "shape": "sphere", "material": { "texture": "noise", "ramp": "fire" } }
  ]
}"#;

#[test]
fn a_layers_role_shares_spawn_what_a_quality_draws_and_thin_it_to_what_it_keeps() {
    let library = parse_effects(&[("shares", SHARES)]).unwrap();
    let many = |quality: Quality, keep: f32| play_at(&library, "shares", 1.0, quality, |i, _| i.keep = keep).particles.len();
    assert_eq!(many(Quality::High, 1.0), 90, "whole at high");
    // Low: cosmetic is not there (30 spawned: gameplay's 10 and identity's 20), identity kept at 0.6.
    let low = many(Quality::Low, 1.0);
    assert!((14..=28).contains(&low), "{low} of 30 at low (22 expected)");
    // Medium: all there, thinned to 10 + 20 * 0.85 + 60 * 0.5 = 57.
    let medium = many(Quality::Medium, 1.0);
    assert!((45..=69).contains(&medium), "{medium} of 90 at medium (57 expected)");
    // No significance: gameplay's share alone, never thinned, whatever the quality.
    for quality in Quality::ALL {
        assert_eq!(many(quality, 0.0), 10, "{quality:?}");
    }
    // Half the significance at high: 10 + (20 + 60) / 2 = 50.
    let half = many(Quality::High, 0.5);
    assert!((38..=62).contains(&half), "{half} of 90 (50 expected)");
    // What is thinned stands in: the survivors are thicker.
    let whole = play_at(&library, "shares", 1.0, Quality::High, |_, _| {});
    let thinned = play_at(&library, "shares", 1.0, Quality::Medium, |_, _| {});
    assert!(thinned.particles[0].opacity > whole.particles[0].opacity);
    // A flipbook emitter's record says the same: its burst's first ones, its rate thinner, its keep.
    let record = |quality: Quality, keep: f32| {
        let out = play_at(&library, "shares", 0.5, quality, |i, o| {
            i.keep = keep;
            o.compact = true;
        });
        out.emitters.first().map(|e| (e.bursts, e.rate, e.keep))
    };
    assert_eq!(record(Quality::High, 1.0), Some((10, 30.0, 1.0)));
    let (bursts, rate, keep) = record(Quality::Low, 1.0).unwrap();
    assert_eq!(bursts, 6, "identity's three fifths of the burst");
    assert!((rate - 18.0).abs() < 1e-3 && (keep - 0.6).abs() < 1e-4, "{rate} a second kept {keep}");
    let (bursts, rate, keep) = record(Quality::Medium, 1.0).unwrap();
    assert!(bursts == 10 && rate == 30.0 && (keep - (0.6 * 0.85 + 0.4 * 0.5)).abs() < 1e-4, "{bursts} {rate} {keep}");
    assert_eq!(record(Quality::High, 0.0), None, "nothing of it is for play");
    // A layer drawn whole or not at all is its highest role's.
    let low = play_at(&library, "shares", 1.0, Quality::Low, |_, _| {});
    assert_eq!((low.ribbons().len(), low.meshes.len()), (1, 0), "the band is identity's, the shell cosmetic");
    assert_eq!(play_at(&library, "shares", 1.0, Quality::Medium, |_, _| {}).meshes.len(), 1);
    assert_eq!(play_at(&library, "shares", 1.0, Quality::High, |i, _| i.keep = 0.0).ribbons().len(), 0);
    // Shares are weights, and must weigh something.
    assert_eq!(layer(&library, "shares", "smoke").role, Roles { gameplay: 0.0, identity: 0.6, cosmetic: 0.4 });
    let nothing = SHARES.replace(r#"{ "identity": 3, "cosmetic": 2 }"#, r#"{ "identity": 0 }"#);
    assert!(parse_effects(&[("shares", &nothing)]).err().unwrap().contains("layer `smoke`: `role`: its shares add up to nothing"));
    let misspelt = SHARES.replace(r#"{ "identity": 3, "cosmetic": 2 }"#, r#"{ "identty": 3 }"#);
    assert!(parse_effects(&[("shares", &misspelt)]).err().unwrap().contains("no role `identty`: did you mean `identity`?"));
}

const GATES: &str = r##"{
  "duration": 1,
  "size": 2,
  "layers": [
    { "name": "fine", "role": "gameplay", "kind": "light", "at_least": "high", "intensity": 1, "radius": 1 },
    { "name": "coarse", "role": "gameplay", "kind": "light", "below": "high", "intensity": 2, "radius": 1 },
    { "name": "between", "role": "gameplay", "kind": "light", "at_least": "medium", "below": "max", "intensity": 3, "radius": 1 },
    { "name": "cloud", "role": "gameplay", "kind": "volume", "shape": "ball", "offset": [0, 1, 0], "dimensions": [2, 1, 2],
      "scale": [1, 3], "density": [0.5, 1.5], "albedo": "#808080", "ramp": "fire", "glow": [2, 0], "heat": 0.25,
      "noise": { "scale": 3, "billow": 0.5, "warp": 0.1 }, "erosion": [0, 0.5], "flow": [0, 1, 0], "swirl": 90,
      "edge": 0.4, "hollow": [0, 0.8] },
    { "name": "stand-in", "role": "gameplay", "kind": "sprites", "without": "volumes", "sprite": "puff",
      "spawn": { "burst": 4 }, "life": 1, "size": 0.5 },
    { "name": "breath", "role": "gameplay", "kind": "volume", "shape": "cone", "offset": [0, 1, 0.5], "dimensions": [1, 0.5, 4],
      "density": 0, "cool": [0, 1], "thin": 0.5, "ragged": 0.25, "core": 0.75, "flow": [0.5, 2, 0.25], "ramp": "fire", "glow": 2 },
    { "name": "dust", "role": "gameplay", "kind": "volume", "shape": "ring", "upright": true, "rotation": [0, 90, 0],
      "intensity": 0.5, "density": 2 }
  ]
}"##;

#[test]
fn layers_are_drawn_only_at_the_qualities_their_gates_say() {
    let library = parse_effects(&[("gates", GATES)]).unwrap();
    let lights = |quality: Quality| {
        let mut lit: Vec<f32> = play_at(&library, "gates", 0.5, quality, |_, _| {}).lights.iter().map(|l| l.intensity).collect();
        lit.sort_by(f32::total_cmp);
        lit
    };
    assert_eq!(lights(Quality::Low), [2.0]);
    assert_eq!(lights(Quality::Medium), [2.0, 3.0]);
    assert_eq!(lights(Quality::High), [1.0, 3.0]);
    assert_eq!(lights(Quality::Max), [1.0]);
    for (from, to) in [(r#""at_least": "medium", "below": "max""#, r#""at_least": "high", "below": "high""#), (r#""below": "high""#, r#""below": "low""#)] {
        let error = parse_effects(&[("gates", &GATES.replace(from, to))]).err().unwrap();
        assert!(error.contains("leave no quality to draw it at"), "{error}");
    }
}

#[test]
fn a_volume_is_played_where_volumes_are_drawn_and_its_stand_in_where_they_are_not() {
    let library = parse_effects(&[("gates", GATES)]).unwrap();
    let plain = play_at(&library, "gates", 0.5, Quality::High, |_, _| {});
    assert!(plain.volumes.is_empty() && plain.particles.len() == 4, "without volumes: the stand-in");
    let out = play_at(&library, "gates", 0.5, Quality::High, |i, o| {
        o.volumetric = true;
        i.scale = 2.0;
        i.intensity = 0.5;
        i.origin = [10.0, 0.0, 0.0];
    });
    assert!(out.particles.is_empty(), "with volumes: no stand-in");
    assert_eq!(out.volumes.len(), 3);
    let cloud = out.volumes[0];
    // Half extents by its scale's curve (2 half way) and the instance's (2), at its offset (the instance's metres).
    assert_eq!(cloud.transform, [[8.0, 0.0, 0.0, 0.0], [0.0, 4.0, 0.0, 0.0], [0.0, 0.0, 8.0, 0.0], [10.0, 2.0, 0.0, 1.0]]);
    assert_eq!(cloud.smoke, [0.21586053, 0.21586053, 0.21586053, 0.5], "its albedo, its density by the instance's intensity");
    assert_eq!(&cloud.fire[..3], &[0.0, 0.5, 0.25], "its ramp, its glow by the intensity, its heat");
    assert!((0.0..10.0).contains(&cloud.fire[3]));
    assert_eq!(cloud.noise, [3.0, 0.5, 0.25, 0.1], "billows, their kind, how eaten away now, the warp");
    assert_eq!(cloud.flow, [0.0, 1.0, 0.0, std::f32::consts::FRAC_PI_2], "swirl is degrees a second in the file");
    assert_eq!(cloud.shape, [integra_render::VfxVolumeShape::Ball as u32 as f32, 0.4, 0.4, 1.0]);
    // A cone: a column laid back along forward, its apex at the layer's place, its far end ahead.
    let breath = out.volumes[1];
    assert_eq!(breath.shape[0], integra_render::VfxVolumeShape::Column as u32 as f32);
    assert_eq!(breath.shape[3], 0.15, "its apex's radius, a share of its far end's");
    let (x, y, z, at) = (breath.transform[0], breath.transform[1], breath.transform[2], breath.transform[3]);
    assert_eq!((x, y, z), ([2.0, 0.0, 0.0, 0.0], [0.0, 0.0, -4.0, 0.0], [0.0, 1.0, 0.0, 0.0]));
    assert_eq!(at, [10.0, 2.0, 5.0, 1.0], "half its length on from its apex at (10, 2, 1)");
    assert_eq!(breath.smoke[3], 0.0, "fire only");
    // Its gas leaves its apex (its own y runs back from its far end), cooling and breaking up as it goes.
    assert_eq!(breath.flow, [0.5, -2.0, 0.25, 0.0], "across, along it from its apex, up");
    assert_eq!(breath.form, [0.5, 0.5, 0.25, 0.75], "cool (half way through its window), thin, ragged, core");
    assert_eq!(cloud.form, [0.0; 4], "none of them unless a file says");
    // A ring, its tube a quarter of its radius; the layer's own intensity thins it too.
    let dust = out.volumes[2];
    assert_eq!((dust.shape[0], dust.shape[3]), (integra_render::VfxVolumeShape::Ring as u32 as f32, 0.25));
    assert_eq!(dust.smoke[3], 0.5);
    assert!(near([dust.transform[0][0], dust.transform[0][1], dust.transform[0][2]], [0.0, 0.0, -2.0], 1e-5), "turned a quarter about y");
    // Its time differs between instances, and between an effect's volumes.
    assert!(cloud.fire[3] != breath.fire[3]);
    for (from, to, says) in [
        (r#""shape": "ball""#, r#""shape": "bal""#, "layer `cloud`: no volume shape `bal`: did you mean `ball`?"),
        (r#""shape": "ball""#, r#""shape": "ball", "taper": 0.5"#, "layer `cloud`: a ball has no `taper`"),
        (r#""ramp": "fire", "glow": 2 }"#, r#""glow": 2 }"#, "layer `breath`: it has `glow` and no `ramp`"),
        (r#""shape": "ring""#, r#""shape": "ring", "without": "volumes""#, "layer `dust`: a volume drawn `without` volumes is never drawn"),
        (r#""without": "volumes""#, r#""without": "volume""#, "layer `stand-in`: no thing to be drawn `without` `volume`: did you mean `volumes`?"),
    ] {
        let error = parse_effects(&[("gates", &GATES.replace(from, to))]).err().unwrap();
        assert!(error.contains(says), "{error}\n  should say: {says}");
    }
}

/// An instance handing its volumes over to their stand-ins plays both while it does: its volumes
/// at the opacity it gives them and ranked by its claim, its stand-ins at the rest of its
/// intensity; wholly handed over, the stand-ins alone, as where volumes are not drawn. Where
/// volumes are not drawn at all, what it gives them does not matter.
#[test]
fn a_volume_handing_over_to_its_stand_in_is_crossfaded_with_it() {
    let library = parse_effects(&[("gates", GATES)]).unwrap();
    let play = |volumetric: bool, volumes: f32| {
        play_at(&library, "gates", 0.5, Quality::High, |i, o| {
            o.volumetric = volumetric;
            i.volumes = volumes;
            i.rank = 3;
        })
    };
    let alpha = |out: &Output| out.particles.iter().map(|p| p.opacity).sum::<f32>();
    let whole = play(true, 1.0);
    assert_eq!((whole.volumes.len(), whole.particles.len()), (3, 0), "marched: the volumes alone");
    assert!(whole.volumes.iter().all(|v| v.rank == 3 && v.opacity == 1.0), "ranked by its claim, whole");
    let stand_in = play(true, 0.0);
    assert_eq!((stand_in.volumes.len(), stand_in.particles.len()), (0, 4), "handed over: the stand-in alone");
    assert_eq!(alpha(&stand_in), alpha(&play(false, 1.0)), "as where volumes are not drawn");
    assert_eq!(play(false, 0.25).particles.len(), 4, "where none is drawn, what it gives them does not matter");
    let half = play(true, 0.25);
    assert_eq!((half.volumes.len(), half.particles.len()), (3, 4), "handing over: both");
    assert!(half.volumes.iter().all(|v| v.opacity == 0.25), "the volumes at what it gives them");
    assert!((alpha(&half) - 0.75 * alpha(&stand_in)).abs() < 1e-5, "the stand-in at the rest: {} of {}", alpha(&half), alpha(&stand_in));
    // The rest of the volume is as it was.
    assert_eq!(half.volumes[0].transform, whole.volumes[0].transform);
    assert_eq!(half.volumes[0].smoke, whole.volumes[0].smoke);
}

#[test]
fn a_layers_own_scale_and_intensity_size_and_dim_it_where_it_stands() {
    let plain = r#"{ "duration": 1, "layers": [
        { "name": "glow", "kind": "sprites", "sprite": "glow", "offset": [0, 1, 0], "spawn": { "burst": 1 }, "life": 1,
          "size": 0.5, "alpha": 0.8, "glow": 2, "color": [1, 1, 1], "velocity": { "speed": 2, "direction": "up" } },
        { "name": "lamp", "kind": "light", "offset": [0, 1, 0], "intensity": 4, "radius": 5 } ] }"#;
    let scaled = plain.replace(r#""kind": "sprites""#, r#""kind": "sprites", "scale": 2, "intensity": 0.5"#).replace(r#""kind": "light""#, r#""kind": "light", "scale": 2"#);
    let library = parse_effects(&[("plain", plain), ("scaled", &scaled)]).unwrap();
    let (a, b) = (play_at(&library, "plain", 0.5, Quality::High, |_, _| {}), play_at(&library, "scaled", 0.5, Quality::High, |_, _| {}));
    assert_eq!((a.particles[0].size, b.particles[0].size), (0.5, 1.0));
    assert_eq!((a.particles[0].opacity, b.particles[0].opacity), (0.8, 0.4));
    assert_eq!((a.particles[0].center, b.particles[0].center), ([0.0, 2.0, 0.0], [0.0, 3.0, 0.0]), "its speed with its size, its offset not");
    assert_eq!((a.lights[0].radius, b.lights[0].radius, b.lights[0].position), (5.0, 10.0, [0.0, 1.0, 0.0]));
}

#[test]
fn a_colour_is_linear_rgb_an_srgb_hex_or_a_black_bodys_with_a_gain() {
    let colour = |text: &str| serde_json::from_str::<Color>(text).map(|c| c.0);
    assert_eq!(colour("[1, 0.5, 0.25]").unwrap(), [1.0, 0.5, 0.25]);
    let hex = colour(r##""#ff8000""##).unwrap();
    assert!(hex[0] == 1.0 && (hex[1] - 0.21586).abs() < 1e-4 && hex[2] == 0.0, "sRGB to linear: {hex:?}");
    assert_eq!(colour(r##""#f80""##).unwrap(), colour(r##""#ff8800""##).unwrap());
    assert_eq!(colour(r##""#ffffff * 4""##).unwrap(), [4.0; 3]);
    // A black body: an ember is orange-red, daylight near white, a hot star blue-white.
    let ember = colour(r#""1800K""#).unwrap();
    assert!(ember[0] == 1.0 && (0.1..0.4).contains(&ember[1]) && ember[2] < 0.05, "{ember:?}");
    let day = colour(r#""6500K""#).unwrap();
    assert!(day.iter().all(|c| *c > 0.9), "{day:?}");
    let star = colour(r#""12000K""#).unwrap();
    assert!(star[2] == 1.0 && star[0] < star[1] && star[1] < 1.0, "{star:?}");
    let (cool, warm) = (blackbody(2000.0), blackbody(3000.0));
    assert!(cool[1] < warm[1] && cool[2] <= warm[2], "hotter is whiter");
    assert_eq!(colour(r#""2200K*3""#).unwrap(), blackbody(2200.0).map(|c| c * 3.0));
    for bad in [r##""#ff80""##, r##""#ggg""##, r#""hot""#, r#""-5K""#, r#""2200K*bright""#, "[1, 2]", "7"] {
        let error = colour(bad).err().unwrap_or_else(|| panic!("{bad} read")).to_string();
        assert!(error.contains("colour"), "{bad}: {error}");
    }
    // Ramp stops are colours too.
    let ramps = br##"{ "fire": [[0.0, "#000"], [0.5, "1800K*2"], [1.0, [6, 5, 4]]] }"##;
    let library = Library::parse(&Sources { ramps, ..Sources::default() }).unwrap();
    let row = library.ramps[0].1;
    assert!(row[0][0] == 0.0 && (row[integra_render::VFX_RAMP_WIDTH - 1][0] - 6.0).abs() < 1e-4);
    let middle = row[integra_render::VFX_RAMP_WIDTH / 2];
    assert!(middle[0] > 1.9 && middle[1] < 0.7, "{middle:?}");
}

#[test]
fn a_gradient_is_a_colour_a_list_or_keys_and_a_flipbooks_is_no_more_than_two() {
    let gradient = |text: &str| serde_json::from_str::<Gradient>(text);
    let one = gradient("[1, 0.5, 0.25]").unwrap();
    assert_eq!((one.stops(), one.at(0.0), one.at(1.0)), (1, [1.0, 0.5, 0.25], [1.0, 0.5, 0.25]));
    let list = gradient(r##"[[1, 0, 0], "#000", [0, 0, 1]]"##).unwrap();
    assert_eq!((list.stops(), list.at(0.25), list.at(0.75), list.at(1.0)), (3, [0.5, 0.0, 0.0], [0.0, 0.0, 0.5], [0.0, 0.0, 1.0]));
    let keys = gradient(r##"{ "keys": [[0.2, [1, 1, 1]], [0.6, "#000000"]] }"##).unwrap();
    assert_eq!((keys.at(0.0), keys.at(0.4), keys.at(0.9)), ([1.0; 3], [0.5; 3], [0.0; 3]));
    assert_eq!(gradient(r#""2000K""#).unwrap().at(0.3), blackbody(2000.0));
    assert!(gradient("[]").is_err() && gradient(r#"{ "keys": [[0.5, [1, 1, 1]], [0.2, [0, 0, 0]]] }"#).is_err());
    assert!(gradient(r##"["#fff", "nope"]"##).err().unwrap().to_string().contains("colour `nope`"));
    // A procedural sprite runs through any gradient over its life.
    let sparks = r##"{ "duration": 2, "layers": [ { "name": "sparks", "kind": "sprites", "sprite": "spark", "spawn": { "burst": 1 },
        "life": 2, "color": ["#ffffff", [1, 0, 0], [0, 0, 0]] } ] }"##;
    let library = parse_effects(&[("sparks", sparks)]).unwrap();
    assert_eq!(play_at(&library, "sparks", 0.5, Quality::High, |_, _| {}).particles[0].color, [1.0, 0.5, 0.5]);
    assert_eq!(play_at(&library, "sparks", 1.5, Quality::High, |_, _| {}).particles[0].color, [0.5, 0.0, 0.0]);
    // A flipbook's colour is its smoke's albedo at birth and death: its record holds the two.
    let smoke = |color: &str| format!(r##"{{ "duration": 2, "layers": [ {{ "name": "smoke", "kind": "sprites", "book": "fire_loop",
        "spawn": {{ "burst": 1 }}, "life": 2, "color": {color} }} ] }}"##);
    let library = parse_effects(&[("smoke", &smoke("[[0.5, 0.5, 0.5], [0.1, 0.1, 0.1]]"))]).unwrap();
    let out = play_at(&library, "smoke", 1.0, Quality::High, |_, o| o.compact = true);
    assert_eq!((out.emitters[0].color, out.emitters[0].color_end), ([0.5; 3], [0.1; 3]));
    assert!(near(play_at(&library, "smoke", 1.0, Quality::High, |_, _| {}).sprites[0].tint, [0.3; 3], 1e-6));
    for three in ["[[1, 1, 1], [0.5, 0.5, 0.5], [0, 0, 0]]", r#"{ "keys": [[0.2, [1, 1, 1]], [1, [0, 0, 0]]] }"#] {
        let error = parse_effects(&[("smoke", &smoke(three))]).err().unwrap();
        assert!(error.contains("layer `smoke`") && error.contains("at most two colours") && error.contains("`ramp`"), "{error}");
    }
    assert!(parse_effects(&[("smoke", &smoke(r#"[1, 1, 1], "color_end": [0, 0, 0]"#))]).err().unwrap().contains("no field `color_end`"));
}

#[test]
fn an_eased_curve_runs_from_one_value_to_the_other_its_own_way() {
    let curve = |text: &str| serde_json::from_str::<Curve>(text);
    let eased = |name: &str| curve(&format!(r#"{{ "ease": "{name}", "from": 2, "to": 4 }}"#)).unwrap();
    for name in EASES {
        let c = eased(name);
        assert!(matches!(c, Curve::Even(_)), "{name} is sampled into even keys");
        assert_eq!((c.at(0.0), c.at(1.0)), (2.0, 4.0), "{name}");
        let steps: Vec<f32> = (0..=32).map(|i| c.at(i as f32 / 32.0)).collect();
        assert!(steps.windows(2).all(|w| w[1] >= w[0] - 1e-6), "{name} never turns back");
    }
    assert_eq!(eased("linear").at(0.25), 2.5);
    assert_eq!(eased("smooth").at(0.5), 3.0);
    assert!((eased("out_cubic").at(0.5) - 3.75).abs() < 1e-4 && (eased("in_cubic").at(0.5) - 2.25).abs() < 1e-4);
    assert!((eased("in_quad").at(0.5) - 2.5).abs() < 1e-4 && (eased("in_out_quad").at(0.25) - 2.25).abs() < 1e-4);
    assert!(eased("in_expo").at(0.5) < 2.1 && eased("out_expo").at(0.5) > 3.9);
    assert!(eased("out_quad").at(0.25) > eased("linear").at(0.25) && eased("out_expo").at(0.25) > eased("out_cubic").at(0.25));
    // Falling works as rising does.
    assert!((curve(r#"{ "ease": "out_quad", "from": 1, "to": 0 }"#).unwrap().at(0.5) - 0.25).abs() < 1e-4);
    for (bad, says) in [
        (r#"{ "ease": "out_cubik", "from": 0, "to": 1 }"#, "no ease `out_cubik`: did you mean `out_cubic`?"),
        (r#"{ "ease": "linear", "from": 0 }"#, "an eased curve has `to`"),
        (r#"{ "ease": "linear", "from": 0, "to": 1, "via": 2 }"#, "no field of an eased curve `via`"),
        (r#"{ "kyes": [[0, 1]] }"#, "a curve is a number"),
        (r#""fast""#, "a curve is a number"),
    ] {
        let error = curve(bad).err().unwrap_or_else(|| panic!("{bad} read")).to_string();
        assert!(error.contains(says), "{bad}: {error}");
    }
}

#[test]
fn angles_are_degrees_in_the_files() {
    let turning = r#"{ "duration": 4, "layers": [
        { "name": "turned", "kind": "sprites", "sprite": "glow", "spawn": { "burst": 1 }, "life": 4, "spin": 90, "spin_rate": 45 },
        { "name": "round", "kind": "sprites", "sprite": "puff", "spawn": { "burst": 1 }, "life": 4, "orbit": 90,
          "shape": { "kind": "ring", "radius": 2 } },
        { "name": "wheel", "kind": "mesh", "shape": "disc", "spin": 90, "rotation": [0, 0, 90],
          "material": { "texture": "noise", "ramp": "fire" } } ] }"#;
    let library = parse_effects(&[("turning", turning)]).unwrap();
    let (start, later) = (play_at(&library, "turning", 0.0, Quality::High, |_, _| {}), play_at(&library, "turning", 1.0, Quality::High, |_, _| {}));
    let quarter = std::f32::consts::FRAC_PI_2;
    assert!((start.particles[0].spin - quarter).abs() < 1e-5 && (later.particles[0].spin - 1.5 * quarter).abs() < 1e-5);
    // A quarter turn about up in a second: where it was is now at right angles, as far out.
    let (a, b) = (start.particles[1].center, later.particles[1].center);
    assert!((integra_math::vec::length(a) - 2.0).abs() < 1e-4 && (integra_math::vec::length(b) - 2.0).abs() < 1e-4);
    assert!(integra_math::vec::dot(a, b).abs() < 1e-3, "{a:?} then {b:?}");
    // The mesh: its x turned up by its rotation about z, then round its own y a quarter a second.
    let x = |out: &Output| [out.meshes[0].transform[0][0], out.meshes[0].transform[0][1], out.meshes[0].transform[0][2]];
    assert!(near(x(&start), [0.0, 1.0, 0.0], 1e-5), "{:?}", x(&start));
    assert!(near(x(&later), [0.0, 1.0, 0.0], 1e-5) && !near([later.meshes[0].transform[2][0], 0.0, 0.0], [start.meshes[0].transform[2][0], 0.0, 0.0], 0.5));
}

const STREAMERS: &str = r#"{
  "duration": 3,
  "layers": [
    { "name": "streamers", "role": "gameplay", "kind": "sprites", "sprite": "spark", "offset": [0, 1, 0], "end": 0.1,
      "spawn": { "burst": 3 }, "life": 3, "size": 0.05, "alpha": 0.8, "color": [1, 0.5, 0.2], "glow": 4,
      "velocity": { "speed": [4, 6], "direction": "up", "spread": 40 }, "gravity": [0, -9.8, 0], "drag": 0.7,
      "turbulence": [0.2, 1],
      "trail": { "length": 0.4, "segments": 4, "width": [2, 0], "alpha": [1, 0.5], "color": [1, 0.5, 0.25], "u_scale": 2,
        "material": { "texture": "noise", "channel": "streaks", "ramp": "fire", "intensity": 2 } } }
  ]
}"#;

#[test]
fn a_trail_is_a_ribbon_along_where_its_particle_has_been() {
    let library = parse_effects(&[("streamers", STREAMERS)]).unwrap();
    let at = |age: f32| play_at(&library, "streamers", age, Quality::High, |_, _| {});
    let now = at(1.0);
    assert_eq!((now.particles.len(), now.ribbons().len()), (3, 3), "a ribbon for each particle drawn");
    assert_eq!(now.materials.len(), 1);
    for ribbon in now.ribbons() {
        assert_eq!(ribbon.points.len(), 5);
        // Its head is its particle now; its points are where that particle was, a tenth of a second apart.
        let head = ribbon.points[0];
        let particle = now.particles.iter().find(|p| p.center == head.position).expect("a trail's head is its particle");
        for (k, point) in ribbon.points.iter().enumerate() {
            let then = at(1.0 - 0.1 * k as f32);
            let was = then.particles.iter().find(|p| p.seed == particle.seed).unwrap();
            assert!(near(point.position, was.center, 1e-4), "point {k}: {:?}, the particle was at {:?}", point.position, was.center);
        }
        // Its width by the particle's diameter, its alpha by the particle's, its colour its own.
        assert!((head.width - 0.2).abs() < 1e-6 && ribbon.points[4].width == 0.0);
        assert!((head.color[3] - 0.8).abs() < 1e-6 && (ribbon.points[4].color[3] - 0.4).abs() < 1e-6);
        assert_eq!(&head.color[..3], &[1.0, 0.5, 0.25]);
        // u is how far the particle had travelled: growing towards the head, by the path between.
        for pair in ribbon.points.windows(2) {
            let along = (pair[0].u - pair[1].u) / 2.0;
            let chord = integra_math::vec::distance(pair[0].position, pair[1].position);
            assert!(along > chord * 0.5 && along < chord * 1.5, "{along} m of path over a chord of {chord} m");
        }
    }
    // Never before its birth: a young particle's trail ends where it was born.
    let young = at(0.2);
    for ribbon in young.ribbons() {
        let tail = ribbon.points.last().unwrap();
        assert!(near(tail.position, [0.0, 1.0, 0.0], 1e-5) && tail.u == 0.0, "{tail:?}");
        assert!(tail.width == 0.0, "its taper runs over what there is of it");
    }
    assert!(at(0.0).ribbons().is_empty(), "no path yet");
    // A trail rides with what is thinned, and is counted by its points.
    let mut out = at(1.0);
    let camera = integra_render::Camera { eye: [0.0, 2.0, 12.0], target: [0.0, 2.0, 0.0], fov_y: 1.0, near: 0.1, far: 100.0, up: integra_render::Camera::UP };
    let cost = measure(&out, &camera, 1.6);
    assert_eq!((cost.ribbons, cost.points), (3, 15));
    out.clear();
    assert!(out.ribbons().is_empty());
    // `"sprite": "none"`: the trail alone.
    let only = STREAMERS.replace(r#""sprite": "spark""#, r#""sprite": "none""#);
    let library = parse_effects(&[("streamers", &only)]).unwrap();
    let out = play_at(&library, "streamers", 1.0, Quality::High, |_, _| {});
    assert_eq!((out.particles.len(), out.ribbons().len()), (0, 3));
    // A flipbook cannot trail, and nothing but a trail needs one.
    let book = STREAMERS.replace(r#""sprite": "spark""#, r#""book": "fire_loop""#).replace(r#""color": [1, 0.5, 0.2], "#, "");
    assert!(parse_effects(&[("streamers", &book)]).err().unwrap().contains("layer `streamers`: a `book` emitter cannot have a `trail`"));
    let bare = r#"{ "layers": [ { "name": "nothing", "kind": "sprites", "sprite": "none", "life": 1 } ] }"#;
    assert!(parse_effects(&[("bare", bare)]).err().unwrap().contains("draws only a `trail`, and it has none"));
    let typo = STREAMERS.replace(r#""segments": 4"#, r#""segmants": 4"#);
    assert!(parse_effects(&[("streamers", &typo)]).err().unwrap().contains("no field `segmants`: did you mean `segments`?"));
}

#[test]
fn a_trail_of_a_particle_riding_with_a_moving_effect_is_laid_through_the_world() {
    let riding = STREAMERS.replace(r#""sprite": "spark""#, r#""sprite": "spark", "attached": true"#).replace(r#""turbulence": [0.2, 1],"#, "");
    let library = parse_effects(&[("riding", &riding)]).unwrap();
    let flying = |age: f32| play_at(&library, "riding", age, Quality::High, |i, _| {
        i.velocity = [10.0, 0.0, 0.0];
        i.origin = [10.0 * age, 0.0, 0.0];
    });
    let now = flying(1.0);
    let ribbons = now.ribbons();
    let particle = now.particles.iter().find(|p| p.center == ribbons[0].points[0].position).unwrap();
    let before = flying(0.9);
    let was = before.particles.iter().find(|p| p.seed == particle.seed).unwrap();
    assert!(near(ribbons[0].points[1].position, was.center, 1e-4), "where it was, the effect a metre back");
}

const BOLT: &str = r#"{
  "duration": 1,
  "size": 2,
  "layers": [
    { "name": "bolt", "role": "gameplay", "kind": "ribbon", "source": "arc", "offset": [0, 10, 0], "to": [1, 0, 2],
      "amplitude": 0.8, "wavelength": 1.5, "speed": 10, "strikes": 3, "phase": 0.2, "branches": 3, "width": 0.6, "light": [50, 9] },
    { "name": "other", "role": "cosmetic", "kind": "ribbon", "source": "arc", "offset": [0, 10, 0], "to": [1, 0, 2],
      "amplitude": 0.8, "wavelength": 1.5, "phase": 0.6 },
    { "name": "aimed", "role": "cosmetic", "kind": "ribbon", "source": "arc", "length": 5, "amplitude": 0.2 }
  ]
}"#;

#[test]
fn an_arc_is_pinned_at_both_ends_jagged_between_and_struck_as_often_as_it_says() {
    let library = parse_effects(&[("bolt", BOLT)]).unwrap();
    let at = |age: f32, seed: u64| play_at(&library, "bolt", age, Quality::High, |i, _| i.seed = seed);
    let out = at(0.01, 5);
    let ribbons = out.ribbons();
    let places = |out: &Output, ribbon: usize| -> Vec<[f32; 3]> { out.ribbons()[ribbon].points.iter().map(|p| p.position).collect() };
    // The first two are the bolt's glow and its channel, the last two pairs the other's and the aimed's.
    let (glow, channel, last) = (&ribbons[0], &ribbons[1], ribbons.len());
    let bolt = places(&out, 1);
    let n = bolt.len() - 1;
    assert_eq!((bolt[0], bolt[n]), ([0.0, 10.0, 0.0], [1.0, 0.0, 2.0]), "pinned where it leaves and exactly where it strikes");
    // It strays from its line, by about its amplitude, and its kinks come at uneven distances.
    let along = integra_math::vec::normalize_or_zero(integra_math::vec::sub(bolt[n], bolt[0]));
    let stray = |p: &[f32; 3]| {
        let off = integra_math::vec::sub(*p, bolt[0]);
        integra_math::vec::length(integra_math::vec::sub(off, integra_math::vec::scale(along, integra_math::vec::dot(off, along))))
    };
    let most = bolt.iter().map(stray).fold(0.0, f32::max);
    assert!(most > 0.2 && most < 0.8 * 2.5, "strays {most} m at most");
    let pieces: Vec<[f32; 3]> = bolt.windows(2).map(|w| integra_math::vec::sub(w[1], w[0])).collect();
    let unit = |v: [f32; 3]| integra_math::vec::normalize_or_zero(v);
    let kinks = pieces.windows(2).filter(|w| integra_math::vec::dot(unit(w[0]), unit(w[1])) < 0.95).count();
    assert!(kinks >= 5, "{kinks} kinks along it");
    let long: Vec<f32> = pieces.iter().map(|p| integra_math::vec::length(*p)).collect();
    let (shortest, longest) = (long.iter().copied().fold(f32::MAX, f32::min), long.iter().copied().fold(0.0, f32::max));
    assert!(longest > 1.5 * shortest, "of uneven lengths: {shortest} to {longest}");
    // Its channel is hair-thin in the middle of its light, white-hot, and nothing of the glow is as bright.
    assert!(channel.points[n / 2].width < 0.15 * glow.points[glow.points.len() / 2].width);
    assert_eq!((glow.points[0].position, glow.points[glow.points.len() - 1].position), (bolt[0], bolt[n]));
    // Its forks leave it where it runs, thinner, and thin to nothing.
    let forks: Vec<_> = ribbons[2..last - 4].chunks(2).map(|pair| &pair[1]).collect();
    assert!(forks.len() >= 3, "{} forks", forks.len());
    for fork in &forks {
        let (root, tip) = (fork.points[0], fork.points[fork.points.len() - 1]);
        assert!(ribbons[1..last - 4].iter().any(|r| r.points.iter().any(|p| p.position == root.position)), "a fork leaves a channel");
        assert!(tip.width < root.width && root.width < channel.points[n / 2].width * 1.2 && tip.color[3] == 0.0);
    }
    // The same instance on the same stroke is the same bolt; the next stroke runs down the same
    // channel with other kinks, and another instance is another bolt.
    assert_eq!(places(&at(0.09, 5), 1), bolt, "the same stroke (10 a second)");
    let next = places(&at(0.11, 5), 1);
    assert_ne!(next, bolt, "the next stroke");
    assert_eq!((next[0], next[n]), (bolt[0], bolt[n]), "still pinned");
    let moved = |other: &[[f32; 3]]| bolt.iter().zip(other).map(|(a, b)| integra_math::vec::distance(*a, *b)).sum::<f32>() / n as f32;
    let another = places(&at(0.01, 6), 1);
    assert!(moved(&next) < 0.6 * moved(&another), "down the same channel: {} against {}", moved(&next), moved(&another));
    // It flares with each stroke and dies between them, and after its last is a faint afterimage; the
    // light it throws goes with it.
    let bright = |age: f32| at(age, 5).ribbons()[1].points[n / 2].color[3];
    let thrown = |age: f32| at(age, 5).lights.first().map_or(0.0, |l| l.intensity);
    assert!(bright(0.001) > 3.0 * bright(0.09) && bright(0.101) > 2.0 * bright(0.09));
    assert!(bright(0.7) < 0.12 * bright(0.001) && bright(0.7) > 0.0, "an afterimage: {}", bright(0.7));
    assert!(thrown(0.001) > 45.0 && thrown(0.7) < 0.12 * thrown(0.001));
    // Struck by nothing (no speed) it holds its shape and its light.
    assert_eq!(places(&out, last - 3), places(&at(0.9, 5), last - 3));
    // Without `to`: to the instance's target, or its length along forward (as a line).
    let aimed = places(&out, last - 1);
    assert_eq!((aimed[0], aimed[aimed.len() - 1]), ([0.0; 3], [0.0, 0.0, 5.0]));
    let targeted = play_at(&library, "bolt", 0.01, Quality::High, |i, _| i.target = Some([3.0, 1.0, 0.0]));
    assert_eq!(*places(&targeted, targeted.ribbons().len() - 1).last().unwrap(), [3.0, 1.0, 0.0]);
    // It lasts no longer than its window: its length is metres, not seconds of path.
    assert_eq!(lasts(&library, library.id("bolt").unwrap()), 1.0);
    assert!(!library.effect(library.id("bolt").unwrap()).trails());
    // What only one or the other has.
    let failed = |from: &str, to: &str| parse_effects(&[("bolt", &BOLT.replace(from, to))]).err().unwrap();
    assert!(failed(r#""source": "arc", "length": 5"#, r#""source": "line", "branches": 2, "length": 5"#).contains("layer `aimed`: only an `arc` has `branches`"));
    assert!(failed(r#""light": [50, 9]"#, r#""material": { "texture": "noise", "ramp": "fire" }"#).contains("layer `bolt`"), "an arc is light alone");
}

#[test]
fn volumes_trails_and_ribbon_points_are_counted_and_held_to_their_budgets() {
    let library = parse_effects(&[("gates", GATES), ("streamers", STREAMERS)]).unwrap();
    let camera = integra_render::Camera { eye: [0.0, 1.0, 20.0], target: [0.0, 1.0, 0.0], fov_y: 1.0, near: 0.1, far: 100.0, up: integra_render::Camera::UP };
    let volumetric = play_at(&library, "gates", 0.5, Quality::High, |_, o| o.volumetric = true);
    let cost = measure(&volumetric, &camera, 1.6);
    assert_eq!(cost.volumes, 3);
    assert!(cost.march > 0.01 && cost.march < 1.0, "{} screens marched", cost.march);
    let near_by = integra_render::Camera { eye: [0.0, 1.0, 3.0], ..camera };
    assert!(measure(&volumetric, &near_by, 1.6).march > cost.march * 5.0, "dearer as the eye comes near");
    assert_eq!(measure(&play_at(&library, "gates", 0.5, Quality::High, |_, _| {}), &camera, 1.6).volumes, 0);
    // The budgets: no volumes below high, ribbons by their points.
    let budgets: Vec<(u32, u32, f32)> = Quality::ALL.map(|q| (Budget::of(q).points, Budget::of(q).volumes, Budget::of(q).march)).to_vec();
    assert_eq!(budgets, [(200, 0, 0.0), (400, 0, 0.0), (800, 3, 1.5), (1200, 4, 2.5)]);
    assert!(cost.over(&Budget::of(Quality::High)).is_empty(), "{:?}", cost.over(&Budget::of(Quality::High)));
    let low = cost.over(&Budget::of(Quality::Low));
    assert!(low.iter().any(|why| why.contains("3 volumes where none are drawn")), "{low:?}");
    let much = Cost { points: 900, volumes: 5, march: 3.0, ..Cost::default() };
    let over = much.over(&Budget::of(Quality::High));
    assert!(over.iter().any(|w| w.starts_with("900 ribbon points, over 800: ")), "{over:?}");
    assert!(over.iter().any(|w| w.starts_with("5 volumes, over 3: ")) && over.iter().any(|w| w.starts_with("3.00 screens of volume marched, over 1.5: ")));
    assert!(Cost { ribbons: 100, ..Cost::default() }.over(&Budget::of(Quality::Low)).is_empty(), "ribbons are counted by their points");
    assert_eq!(much.most(cost).volumes, 5);
    // What an effect reaches: its volumes (their boxes) and its particles' trails among it.
    let volumes = Draws { volumes: true, fog: true, decals: true, simulated: false };
    let reach = bake(&library, library.id("gates").unwrap(), Quality::High, volumes).reach;
    assert!(reach >= 6.0, "the cloud's box reaches {reach} m");
    let plain = bake(&library, library.id("gates").unwrap(), Quality::High, Draws::default());
    assert_eq!(plain.most.all().soft(), 4, "its stand-in, where volumes are not drawn");
    assert!(bake(&library, library.id("streamers").unwrap(), Quality::High, volumes).reach > 1.5);
}

const SOUND: &str = r#"{
  "duration": 1.2,
  "size": 1.4,
  "params": { "heat": 1 },
  "layers": [
    { "name": "flash", "role": "gameplay", "kind": "sprites", "sprite": "glow", "end": 0.05, "spawn": { "burst": 1 },
      "life": 0.08, "size": [1.5, 1.9], "alpha": [1, 0], "color": [1, 0.8, 0.5], "glow": "=5 * heat" },
    { "name": "fire", "role": { "gameplay": 1, "identity": 2 }, "kind": "sprites", "book": "fire_loop", "ramp": "fire",
      "end": 0.05, "spawn": { "burst": 9 }, "life": [0.8, 1.2], "size": [0.6, 1.0], "size_random": [0.8, 1.2],
      "alpha": [0, 1, 0], "glow": [2, 0], "spin": [0, 360], "frames": "life" },
    { "name": "smoke", "kind": "sprites", "book": "fire_loop", "end": 0.3, "spawn": { "burst": 3 }, "life": 2,
      "size": [0.6, 1.6], "alpha": [0, 0.6, 0], "erosion": [0, 0.2, 0.7], "color": [0.07, 0.065, 0.06], "spin": [0, 360] },
    { "name": "sparks", "role": "cosmetic", "kind": "sprites", "sprite": "spark", "end": 0.05, "spawn": { "burst": 40 },
      "life": [0.5, 1], "size": 0.02, "color": [1, 0.5, 0.1], "glow": [8, 0], "velocity": { "speed": [3, 8] } },
    { "name": "streamers", "role": "cosmetic", "kind": "sprites", "sprite": "spark", "end": 0.05, "spawn": { "burst": 6 },
      "life": [0.5, 1], "size": 0.03, "color": [1, 0.5, 0.1], "glow": [8, 0], "velocity": { "speed": [6, 9] },
      "trail": { "length": 0.2, "material": { "texture": "noise", "channel": "streaks", "ramp": "fire" } } },
    { "name": "tongue", "kind": "ribbon", "source": "line", "length": 2, "end": 0.4, "fade": [1, 0],
      "material": { "texture": "noise", "channel": "streaks", "ramp": "fire", "intensity": 1.2 } },
    { "name": "cloud", "kind": "volume", "shape": "ball", "density": [0, 1, 0], "ramp": "fire", "glow": [1, 0] },
    { "name": "billows", "kind": "sprites", "without": "volumes", "book": "fire_loop", "ramp": "fire", "end": 0.05,
      "spawn": { "burst": 4 }, "life": 1.2, "size": [0.5, 1.2], "size_random": [0.8, 1.2], "alpha": [0, 0.8, 0],
      "spin": [0, 360] },
    { "name": "light", "role": "gameplay", "kind": "light", "color": [1, 0.55, 0.2], "intensity": [8, 0], "radius": 12 }
  ]
}"#;

/// What lint finds in `json`: each finding's code and layer.
fn found(json: &str) -> Vec<(&'static str, String)> {
    let library = parse_effects(&[("effect", json)]).unwrap_or_else(|e| panic!("{e}"));
    let findings = lint(&library, library.id("effect").unwrap());
    for finding in &findings {
        assert!(finding.message.len() > 60 && finding.message.contains('`'), "a finding says what to change: {finding:?}");
    }
    findings.into_iter().map(|f| (f.code, f.layer.unwrap_or_default())).collect()
}

#[test]
fn lint_is_silent_on_a_sound_effect_and_names_each_mistake_where_it_is_made() {
    assert_eq!(found(SOUND), [], "a sound effect has no findings");
    let with = |from: &str, to: &str| {
        assert!(SOUND.contains(from), "{from}");
        found(&SOUND.replace(from, to))
    };
    // Each mistake alone is found, at its layer, and nothing else is.
    for (from, to, code, layer) in [
        (r#""life": 0.08, "size": [1.5, 1.9]"#, r#""life": 0.4, "size": [1.5, 1.9]"#, "haze-ball", "flash"),
        (r#""life": 0.08, "size": [1.5, 1.9]"#, r#""life": 0.08, "size": [3, 4]"#, "haze-ball", "flash"),
        (r#""size_random": [0.8, 1.2],
      "alpha": [0, 1, 0], "glow": [2, 0], "spin": [0, 360]"#, r#""alpha": [0, 1, 0], "glow": [2, 0]"#, "picket-fence", "fire"),
        (r#""alpha": [0, 0.6, 0], "erosion": [0, 0.2, 0.7]"#, r#""alpha": [0, 0.6, 0.5]"#, "pop-out", "smoke"),
        (r#""alpha": [0, 0.6, 0], "erosion": [0, 0.2, 0.7], "color": [0.07, 0.065, 0.06]"#, r#""alpha": [0, 0.9, 0], "lit": 1, "color": [0.01, 0.01, 0.01]"#, "dirt-clumps", "smoke"),
        (r#""alpha": [0, 1, 0], "glow": [2, 0]"#, r#""alpha": [0, 1, 0], "glow": [6, 0]"#, "too-bright", "fire"),
        (r#""spawn": { "burst": 3 }, "life": 2"#, r#""spawn": { "burst": 3 }, "life": 5"#, "past-duration", "smoke"),
        (r#""length": 2, "end": 0.4"#, r#""length": 2, "end": 2.5"#, "past-duration", "tongue"),
        (r#""spawn": { "burst": 6 }"#, r#""spawn": { "burst": 60 }"#, "trail-cost", "streamers"),
        (r#""role": "cosmetic", "kind": "sprites", "sprite": "spark", "end": 0.05, "spawn": { "burst": 40 }"#, r#""role": "gameplay", "kind": "sprites", "sprite": "spark", "end": 0.05, "spawn": { "burst": 60 }"#, "gameplay-heavy", "sparks"),
        (r#""without": "volumes", "#, "", "volume-no-stand-in", "cloud"),
        (r#""glow": "=5 * heat""#, r#""glow": 5"#, "unused-param", ""),
    ] {
        assert_eq!(with(from, to), [(code, layer.to_string())], "{to}");
    }
    // The alpha that ends a pop may be eaten away, shrunk away or glowed out instead.
    assert_eq!(with(r#""alpha": [0, 0.6, 0], "erosion": [0, 0.2, 0.7]"#, r#""alpha": [0, 0.6, 0.5], "erosion": [0, 0.2, 0.9]"#), []);
    // A volume that is only richness needs no stand-in.
    assert_eq!(with(r#""name": "cloud", "kind": "volume""#, r#""name": "cloud", "role": "cosmetic", "kind": "volume""#).iter().filter(|f| f.0 == "volume-no-stand-in").count(), 0);
    // What makes an effect look stamped: a circle drawn with a compass, a ball of glass, a bolt that
    // stands there, beads, a flood of one colour. Each beside what it should be.
    let alone = |layer: &str| {
        found(&format!(r#"{{ "duration": 1, "size": 1, "layers": [ {{ "name": "told", "role": "gameplay", "kind": "light", "intensity": 1, "radius": 2 }}, {{ "name": "it", {layer} }} ] }}"#))
    };
    let ring = |shape: &str, more: &str| format!(r#""kind": "mesh", "shape": "{shape}", "scale": [0.2, 2], "end": 0.3, "material": {{ "texture": "noise", "ramp": "fire" }}{more}"#);
    assert_eq!(alone(&ring("band", "")), [], "a band is broken unless it says not");
    assert_eq!(alone(&ring("band", r#", "broken": 0"#)), [("perfect-circle", "it".to_string())]);
    assert_eq!(alone(&ring("sphere", "")), [("perfect-circle", "it".to_string())]);
    assert_eq!(alone(&ring("sphere", r#", "broken": 0.6"#)), []);
    assert_eq!(alone(&ring("band", r#", "broken": 0"#).replace("[0.2, 2]", "1")), [], "a seal someone drew stands still");
    assert_eq!(alone(&ring("sphere", "").replace("[0.2, 2]", r#"{ "keys": [[0, 0.3], [0.06, 1], [1, 1]] }"#)), [], "a body that has its size at once");
    let bolt = |more: &str| format!(r#""kind": "ribbon", "source": "arc", "to": [0, 5, 0], "amplitude": 0.4, "width": 0.5, {more}"#);
    assert_eq!(alone(&bolt(r#""speed": 12, "strikes": 3, "end": 0.4"#)), []);
    assert_eq!(alone(&bolt(r#""end": 0.6"#)), [("held-bolt", "it".to_string())], "one stroke that stands");
    assert_eq!(alone(&bolt(r#""speed": 12"#)), [("held-bolt", "it".to_string())], "struck again and again for a second");
    assert_eq!(alone(&bolt(r#""speed": 12"#).replace(r#""width": 0.5"#, r#""width": 0.1"#)), [], "a crackle may go on");
    assert_eq!(alone(&bolt(r#""speed": 12"#).replace("[0, 5, 0]", "[0, 2, 0]")), [], "so may the arcs of a shot");
    let dots = |more: &str| format!(r#""kind": "sprites", "sprite": "spark", "end": 0.05, "size": 0.02, "glow": [5, 0], {more}"#);
    let flung = |speed: &str| dots(&format!(r#""spawn": {{ "burst": 20 }}, "life": [0.2, 0.5], "stretch": 0.03, "velocity": {{ "speed": {speed} }}"#));
    assert_eq!(alone(&flung("[2, 9]")), []);
    assert_eq!(alone(&flung("9").replace("[0.2, 0.5]", "0.5")), [("beads", "it".to_string())], "abreast");
    let laid = dots(r#""spawn": { "burst": 12 }, "life": [0.2, 0.5], "shape": { "kind": "line", "length": 2 }"#);
    assert_eq!(alone(&laid), [("beads", "it".to_string())], "strung along a line");
    assert_eq!(alone(&laid.replace(r#""size": 0.02"#, r#""size": 0.02, "size_random": [0.4, 1.4]"#)), []);
    let lamp = |intensity: &str, color: &str| format!(r#""kind": "light", "color": {color}, "intensity": {intensity}, "radius": 30"#);
    assert_eq!(alone(&lamp("[60, 0]", "[0.3, 0.4, 1]")), [("flood", "it".to_string())]);
    assert_eq!(alone(&lamp("[4, 0]", "[0.3, 0.4, 1]")), [], "it reaches a few metres");
    assert_eq!(alone(&lamp("[60, 0]", "[0.9, 0.95, 1]")), [], "near white");
    let arc = |more: &str| bolt(&format!(r#""speed": 12, "color": [0.3, 0.4, 1], "light": [60, 30]{more}"#)).replace(r#""width": 0.5"#, r#""width": 0.1"#);
    assert_eq!(alone(&arc("")), [("flood", "it".to_string())], "a crackle that lights the whole place blue as long as it goes on");
    assert_eq!(alone(&arc(r#", "strikes": 2"#)), [], "two strokes are gone in a few frames");
    // Fire with no light of its own is noted, not warned of: it may play with one that has.
    let unlit = SOUND.replace(r#""name": "light", "role": "gameplay", "kind": "light""#, r#""name": "light", "role": "gameplay", "kind": "light", "start": 5"#);
    assert!(parse_effects(&[("effect", &unlit)]).is_err(), "a layer starting after the end is an error, not a finding");
    let dark = r#"{ "duration": 1, "layers": [ { "name": "fire", "role": "gameplay", "kind": "sprites", "book": "fire_loop",
        "ramp": "fire", "spawn": { "burst": 2 }, "life": 1, "alpha": [0, 1, 0], "glow": 2, "spin": [0, 360] } ] }"#;
    let library = parse_effects(&[("effect", dark)]).unwrap();
    let findings = lint(&library, library.id("effect").unwrap());
    assert_eq!(findings.len(), 1);
    assert_eq!((findings[0].code, findings[0].severity, findings[0].layer.clone()), ("no-light", Severity::Note, None));
    assert_eq!(serde_json::to_value(&findings[0]).unwrap()["severity"], "note");
    // A part answers for neither a light nor a gameplay layer: whoever uses it does.
    assert_eq!(found(&dark.replace(r#""duration": 1,"#, r#""duration": 1, "part": true,"#).replace(r#""role": "gameplay", "#, "")), []);
}

#[test]
fn lint_finds_what_is_wrong_with_an_effect_as_a_whole() {
    // Nothing for play; everything for play.
    let none = SOUND.replace(r#""role": "gameplay", "#, "").replace(r#""role": { "gameplay": 1, "identity": 2 }, "#, "");
    assert_eq!(found(&none), [("no-gameplay", String::new())]);
    let all = r#"{ "duration": 1, "layers": [
        { "name": "a", "role": "gameplay", "kind": "light", "intensity": 1, "radius": 1 },
        { "name": "b", "role": "gameplay", "kind": "light", "intensity": 1, "radius": 1 },
        { "name": "c", "role": "gameplay", "kind": "light", "intensity": 1, "radius": 1 } ] }"#;
    assert_eq!(found(all), [("all-gameplay", String::new())]);
    // Three additive ribbons over each other, said once; tinted and dimmed, or apart, they are not.
    let ribbon = |name: &str, more: &str| format!(r#"{{ "name": "{name}", "role": "gameplay", "kind": "ribbon", "source": "path", {more}
        "material": {{ "texture": "noise", "ramp": "fire", "intensity": 1 }} }}"#);
    let stacked = |a: &str, b: &str, c: &str| format!(r#"{{ "duration": 1, "layers": [ {}, {}, {},
        {{ "name": "light", "kind": "light", "intensity": 1, "radius": 5 }} ] }}"#, ribbon("one", a), ribbon("two", b), ribbon("three", c));
    assert_eq!(found(&stacked("", "", "")), [("peach-ribbons", "one".to_string())]);
    assert_eq!(found(&stacked(r#""color": [0.6, 0.4, 0.2],"#, r#""color": [0.6, 0.4, 0.2],"#, "")), []);
    assert_eq!(found(&stacked("", "", r#""offset": [0, 2, 0],"#)), []);
    assert_eq!(found(&stacked("", "", r#""start": 0.6,"#).replace(r#""name": "one", "role": "gameplay", "kind": "ribbon", "source": "path","#, r#""name": "one", "role": "gameplay", "kind": "ribbon", "source": "path", "end": 0.5,"#)), []);
    // A flight's heart that does not ride with it.
    let flight = |heart: &str| format!(r#"{{ "duration": 2, "layers": [
        {{ "name": "wake", "role": "gameplay", "kind": "ribbon", "source": "path", "material": {{ "texture": "noise", "ramp": "embers" }} }},
        {{ "name": "heart", "kind": "sprites", "book": "fire_loop", "ramp": "embers", {heart} "spawn": {{ "burst": 2 }}, "life": 2,
          "alpha": [1, 0], "spin": [0, 360] }} ] }}"#);
    let embers = r#"{ "fire": [[0, [0, 0, 0]], [1, [6, 5, 4]]], "embers": [[0, [0, 0, 0]], [1, [1.5, 0.5, 0.1]]] }"#;
    let codes = |json: String| {
        let library = Library::parse(&Sources {
            textures: vec![("fire_loop", BOOK.as_bytes()), ("noise", NOISE.as_bytes())],
            ramps: embers.as_bytes(),
            effects: vec![("flight", json.as_bytes())],
            ..Default::default()
        })
        .unwrap();
        lint(&library, library.id("flight").unwrap()).into_iter().map(|f| (f.code, f.layer.unwrap_or_default())).collect::<Vec<_>>()
    };
    assert_eq!(codes(flight("")), [("left-behind", "heart".to_string())]);
    assert_eq!(codes(flight(r#""attached": true, "held": true,"#)), []);
    // Played on a figure (it spawns on a body: a dash), what it leaves where it set off is meant to
    // stay there.
    assert_eq!(codes(flight(r#""shape": { "body": "surface" },"#)), []);
}


// ---- Fitting, stand-ins for fog, periods, roles set by a use, fields that do nothing ----

const MATERIAL: &str = r#"{ "texture": "noise", "ramp": "fire" }"#;

/// A part with a layer of every kind and every length a layer's size governs.
fn fitted() -> String {
    format!(
        r#"{{ "part": true, "duration": 2, "size": 1, "layers": [
        {{ "name": "bolt", "kind": "ribbon", "source": "arc", "offset": [0, 4, 0], "to": [1, 0, 2],
          "amplitude": 0.3, "wavelength": 0.5, "branches": 1, "width": 0.2, "light": [8, 4] }},
        {{ "name": "beam", "kind": "ribbon", "source": "line", "offset": [0, 1, 0], "to": [0, 1, 3], "segments": 2, "width": 0.1,
          "material": {MATERIAL} }},
        {{ "name": "snake", "kind": "ribbon", "source": "wave", "length": 0.5, "segments": 8, "amplitude": 0.4,
          "wavelength": 2, "width": 0.3, "distort": 0.2, "material": {{ "texture": "noise" }} }},
        {{ "name": "haze", "kind": "sprites", "book": "fire_loop", "distort": 0.04, "soft": 0.3, "spawn": {{ "burst": 2 }},
          "life": 2, "size": 0.6, "shape": {{ "kind": "sphere", "radius": 0.5 }},
          "velocity": {{ "speed": 1, "direction": "up" }}, "turbulence": [0.2, 1] }},
        {{ "name": "smoke", "kind": "sprites", "book": "fire_loop", "soft": 0.3, "spawn": {{ "burst": 2 }}, "life": 2,
          "size": 0.6, "shape": {{ "kind": "line", "length": 2 }} }},
        {{ "name": "sparks", "kind": "sprites", "sprite": "spark", "spawn": {{ "burst": 3 }}, "life": 2, "size": 0.05,
          "velocity": {{ "speed": [2, 3] }}, "stretch": 0.1,
          "trail": {{ "length": 0.3, "segments": 3, "u_scale": 2, "material": {MATERIAL} }} }},
        {{ "name": "front", "kind": "mesh", "shape": "sphere", "distort": 0.4, "offset": [0, 0.5, 0], "dimensions": [2, 2, 2],
          "scale": [0.5, 1], "material": {{ "texture": "noise" }} }},
        {{ "name": "lamp", "kind": "light", "offset": [0, 1, 0], "intensity": 4, "radius": 5 }},
        {{ "name": "mist", "kind": "fog", "offset": [1, 0, 0], "radius": 2, "density": 0.5 }},
        {{ "name": "cloud", "kind": "volume", "shape": "cone", "offset": [0, 0, 0.5], "dimensions": [1, 0.5, 3], "density": 1 }}
      ] }}"#
    )
}

/// Every number of `a` and `b` in turn, to hold one against the other.
fn close(what: &str, a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len(), "{what}: as many numbers");
    for (k, (x, y)) in a.iter().zip(b).enumerate() {
        assert!((x - y).abs() <= 1e-4 * x.abs().max(y.abs()).max(1.0), "{what}, number {k}: {x} against {y}");
    }
}

/// What an effect handed over, as numbers: every place and length of every primitive.
fn numbers(out: &Output) -> Vec<(&'static str, Vec<f32>)> {
    let flat = |t: &[[f32; 4]; 4]| t.iter().flatten().copied().collect::<Vec<f32>>();
    vec![
        ("ribbon points", out.ribbons().iter().flat_map(|r| r.points).flat_map(|p| [p.position[0], p.position[1], p.position[2], p.width, p.u]).collect()),
        ("sprites", out.sprites.iter().flat_map(|s| [s.position[0], s.position[1], s.position[2], s.size, s.soft, s.emissive]).collect()),
        ("particles", out.particles.iter().flat_map(|p| [p.center[0], p.center[1], p.center[2], p.size, p.stretch[0], p.stretch[1], p.stretch[2]]).collect()),
        ("meshes", out.meshes.iter().flat_map(|m| flat(&m.transform)).collect()),
        ("materials", out.materials.iter().map(|m| m.look[1]).collect()),
        ("lights", out.lights.iter().flat_map(|l| [l.position[0], l.position[1], l.position[2], l.radius, l.intensity]).collect()),
        ("fog", out.fog.iter().flat_map(|f| [f.centre[0], f.centre[1], f.centre[2], f.radius, f.density]).collect()),
        ("volumes", out.volumes.iter().flat_map(|v| flat(&v.transform)).chain(out.volumes.iter().map(|v| v.smoke[3])).collect()),
    ]
}

#[test]
fn a_part_fitted_twice_as_big_is_the_part_played_twice_as_big() {
    let host = |size: f32, offset: f32| format!(r#"{{ "duration": 2, "size": {size}, "layers": [ {{ "use": "fitted", "offset": [0, 0, {offset}] }} ] }}"#);
    let library = parse_effects(&[("fitted", &fitted()), ("one", &host(1.0, 0.0)), ("two", &host(2.0, 0.0)), ("moved", &host(2.0, 1.0))]).unwrap();
    let origin = [3.0, 0.0, 10.0];
    let played = |name: &str, scale: f32| {
        play_at(&library, name, 1.0, Quality::High, |i, o| {
            (i.origin, i.velocity, i.scale) = (origin, [0.0, 0.0, 5.0], scale);
            (o.volumetric, o.draws_fog) = (true, true);
        })
    };
    let (small, fitted, scaled) = (played("one", 1.0), played("two", 1.0), played("one", 2.0));
    // Fitted by the use and scaled by whoever plays it are one thing, for every kind of layer.
    let (a, b) = (numbers(&fitted), numbers(&scaled));
    for ((what, a), (_, b)) in a.iter().zip(&b) {
        assert!(!a.is_empty(), "{what}: the part has some");
        close(what, a, b);
    }
    // And that thing is twice the size: a bolt and a beam end twice as far from the origin, twice
    // as wide, their material drawn out as far (so u, in material units, is what it was).
    let from = |p: [f32; 3]| integra_math::vec::sub(p, origin);
    let (ribbons, twice) = (small.ribbons(), fitted.ribbons());
    for ribbon in 0..3 {
        for (p, q) in ribbons[ribbon].points.iter().zip(twice[ribbon].points) {
            assert!(near(from(q.position), integra_math::vec::scale(from(p.position), 2.0), 1e-4), "ribbon {ribbon}: {q:?} against {p:?}");
            close("a ribbon's width and u", &[q.width, q.u], &[p.width * 2.0, p.u]);
        }
    }
    let bolt = twice[0].points;
    assert!(near(from(bolt[0].position), [0.0, 8.0, 0.0], 1e-5) && near(from(bolt[bolt.len() - 1].position), [2.0, 0.0, 4.0], 1e-5), "its `offset` and its `to`");
    // The use's own `offset` moves both ends, and is this effect's own length: not fitted.
    let moved = played("moved", 1.0);
    let bolt = moved.ribbons()[0].points;
    assert!(near(from(bolt[0].position), [0.0, 8.0, 1.0], 1e-5) && near(from(bolt[bolt.len() - 1].position), [2.0, 0.0, 5.0], 1e-5));
    // A flipbook softens twice as far in front of the scene, and a distortion bends twice as far
    // across a rise twice as wide (four times the strength for every whole a metre).
    assert_eq!(small.sprites.len(), 4);
    for (s, t) in small.sprites.iter().zip(&fitted.sprites) {
        close("a sprite's softness", &[t.soft], &[s.soft * 2.0]);
        let distorts = s.book & integra_render::VfxSprite::DISTORT != 0;
        close("a sprite's distortion", &[t.emissive], &[s.emissive * if distorts { 4.0 } else { 1.0 }]);
    }
    let strengths = |out: &Output| out.materials.iter().filter(|m| m.flags() & integra_render::VfxMaterial::DISTORT != 0).map(|m| m.look[1]).collect::<Vec<_>>();
    close("the distorting materials", &strengths(&fitted), &strengths(&small).iter().map(|s| s * 4.0).collect::<Vec<_>>());
    assert_eq!(strengths(&small), [0.2, 0.4], "the ribbon's and the mesh's");
    // What is the world's own is not sized: what falls, falls as fast.
    let rain = r#"{ "part": true, "duration": 2, "layers": [ { "name": "drop", "kind": "sprites", "sprite": "drop",
        "spawn": { "burst": 1 }, "life": 2, "size": 0.1, "gravity": [0, -2, 0] } ] }"#;
    let wet = |size: f32| format!(r#"{{ "duration": 2, "size": {size}, "layers": [ {{ "use": "rain" }} ] }}"#);
    let library = parse_effects(&[("rain", rain), ("one", &wet(1.0)), ("two", &wet(2.0))]).unwrap();
    let drop = |name: &str| play_at(&library, name, 1.0, Quality::High, |_, _| {}).particles[0];
    assert_eq!((drop("one").center, drop("two").center), ([0.0, -1.0, 0.0], [0.0, -1.0, 0.0]));
    assert_eq!((drop("one").size, drop("two").size), (0.1, 0.2));
}

const VEIL: &str = r#"{
  "duration": 2,
  "layers": [
    { "name": "veil", "kind": "fog", "radius": 3, "density": 0.6 },
    { "name": "wisps", "kind": "sprites", "without": "fog", "sprite": "puff", "spawn": { "burst": 5 }, "life": 2,
      "size": 1.2, "alpha": [0, 0.4, 0] },
    { "name": "flash", "role": "gameplay", "kind": "light", "intensity": [2, 0], "radius": 4 }
  ]
}"#;

#[test]
fn fog_is_played_where_fog_is_drawn_and_its_stand_in_where_it_is_not() {
    let library = parse_effects(&[("veil", VEIL)]).unwrap();
    let plain = play_at(&library, "veil", 1.0, Quality::High, |_, _| {});
    assert_eq!((plain.fog.len(), plain.particles.len()), (0, 5), "no volumetric light: the stand-in");
    let foggy = play_at(&library, "veil", 1.0, Quality::High, |_, o| o.draws_fog = true);
    assert_eq!((foggy.fog.len(), foggy.particles.len()), (1, 0), "with it: the fog, and no stand-in");
    // Whether volumes are drawn is another matter.
    let volumes = play_at(&library, "veil", 1.0, Quality::High, |_, o| o.volumetric = true);
    assert_eq!((volumes.fog.len(), volumes.particles.len()), (0, 5));
    // Fog an effect needs and nothing to stand in for it is a finding; richness is not.
    let codes = |json: &str| found(json).into_iter().filter(|f| f.0.ends_with("stand-in")).collect::<Vec<_>>();
    assert_eq!(codes(VEIL), []);
    assert_eq!(codes(&VEIL.replace(r#""without": "fog", "#, "")), [("fog-no-stand-in", "veil".to_string())]);
    assert_eq!(codes(&VEIL.replace(r#""without": "fog", "#, "").replace(r#""name": "veil", "#, r#""name": "veil", "role": "cosmetic", "#)), []);
    // A volume's stand-in does not stand in for fog.
    assert_eq!(codes(&VEIL.replace(r#""without": "fog""#, r#""without": "volumes""#)), [("fog-no-stand-in", "veil".to_string())]);
    for (from, to, says) in [
        (r#""kind": "fog", "#, r#""kind": "fog", "without": "fog", "#, "layer `veil`: fog drawn `without` fog is never drawn"),
        (r#""without": "fog""#, r#""without": "fogg""#, "layer `wisps`: no thing to be drawn `without` `fogg`: did you mean `fog`?"),
    ] {
        let error = parse_effects(&[("veil", &VEIL.replace(from, to))]).err().unwrap();
        assert!(error.contains(says), "{error}\n  should say: {says}");
    }
    // A `use` marks all it brings as a stand-in for fog, as for volumes.
    let host = r#"{ "duration": 2, "layers": [ { "use": "veil", "without": "fog" } ] }"#;
    let library = parse_effects(&[("veil", &VEIL.replace(r#"{ "name": "veil", "kind": "fog", "radius": 3, "density": 0.6 },"#, "")), ("host", host)]).unwrap();
    assert_eq!(layer(&library, "host", "veil/flash").without, Some(Without::Fog));
    // But not what the part made a stand-in for something else: a layer stands in for one thing.
    let other = r#"{ "duration": 2, "layers": [ { "use": "veil", "without": "volumes" } ] }"#;
    let error = parse_effects(&[("veil", VEIL), ("host", other)]).err().unwrap();
    assert!(error.contains("layer `veil` uses `veil`: its layer `wisps` is drawn `without` fog already"), "{error}");
}

const AURA: &str = r#"{
  "layers": [
    { "name": "pulse", "role": "gameplay", "kind": "light", "period": 2, "intensity": [0, 4, 0], "radius": [3, 5, 3] },
    { "name": "shell", "kind": "mesh", "shape": "sphere", "period": 4, "scale": [1, 2, 1], "alpha": 0.5,
      "material": { "texture": "noise", "ramp": "fire" } }
  ]
}"#;

#[test]
fn a_layer_with_a_period_runs_its_windows_curves_again_and_again() {
    let library = parse_effects(&[("aura", AURA)]).unwrap();
    let light = |age: f32| play_at(&library, "aura", age, Quality::High, |_, _| {}).lights.first().map(|l| (l.intensity, l.radius));
    assert_eq!(light(0.5), Some((2.0, 4.0)), "a quarter of the way through its period");
    assert_eq!(light(1.0), Some((4.0, 5.0)));
    assert_eq!(light(2.5), light(0.5), "and round again: a function of its age alone");
    assert_eq!(light(1000.5), light(0.5));
    let size = |age: f32| play_at(&library, "aura", age, Quality::High, |_, _| {}).meshes[0].transform[0][0];
    assert_eq!((size(0.0), size(1.0), size(2.0), size(5.0)), (1.0, 1.5, 2.0, 1.5), "each layer on its own period");
    // Without one, a window that never ends reads its curves at 0: the light is dark for ever,
    // and lint says so.
    let still = AURA.replace(r#""period": 2, "#, "");
    let library = parse_effects(&[("aura", &still)]).unwrap();
    assert!(play_at(&library, "aura", 1.0, Quality::High, |_, _| {}).lights.is_empty());
    assert_eq!(found(AURA), []);
    let frozen = found(&still);
    assert_eq!(frozen, [("frozen-curve", "pulse".to_string())]);
    // A volume's form runs over its window as its other curves do.
    let gas = r#"{ "name": "gas", "role": "cosmetic", "kind": "volume", "shape": "column", "cool": [0, 1], "thin": 0.5 }, { "name": "pulse""#;
    assert_eq!(found(&AURA.replace(r#"{ "name": "pulse""#, gas)), [("frozen-curve", "gas".to_string())]);
    assert_eq!(found(&AURA.replace(r#"{ "name": "pulse""#, &gas.replace(r#""cool""#, r#""period": 3, "cool""#))), []);
    // A window that ends runs its curves over its period too, not once over the window.
    let ending = AURA.replace(r#""layers""#, r#""duration": 8, "layers""#);
    let library = parse_effects(&[("aura", &ending)]).unwrap();
    assert_eq!(play_at(&library, "aura", 3.0, Quality::High, |_, _| {}).lights[0].intensity, 4.0);
    assert_eq!(found(&ending.replace(r#""period": 2, "#, "")), [], "over a window that ends, its curves move");
    for (from, to, says) in [
        (r#""period": 2"#, r#""period": 0"#, "layer `pulse`: its `period` (seconds) must be above 0"),
        (r#""period": 2"#, r#""perid": 2"#, "layer `pulse`: no field `perid`: did you mean `period`?"),
        (
            r#"{ "name": "pulse", "role": "gameplay", "kind": "light", "period": 2, "intensity": [0, 4, 0], "radius": [3, 5, 3] }"#,
            r#"{ "name": "pulse", "kind": "sprites", "sprite": "glow", "period": 2, "life": 1 }"#,
            "layer `pulse`: a `sprites` layer has no `period`",
        ),
    ] {
        let error = parse_effects(&[("aura", &AURA.replace(from, to))]).err().unwrap();
        assert!(AURA.contains(from) && error.contains(says), "{error}\n  should say: {says}");
    }
}

#[test]
fn a_use_says_what_layers_of_the_used_effect_are_for_here() {
    // The part has no layer for play but its lamp; a variant makes its ring what the player must
    // see, thins its sparks its own way, and caps the rest.
    let variant = r#"{ "duration": 2, "size": 2, "layers": [
        { "use": "shower", "role": "cosmetic", "roles": { "ring": "gameplay", "sparks": { "identity": 1, "cosmetic": 1 } } } ] }"#;
    let library = parse_effects(&[("shower", SHOWER), ("variant", variant)]).unwrap();
    assert_eq!(layer(&library, "variant", "shower/ring").role, Roles::of(Role::Gameplay), "raised");
    assert_eq!(layer(&library, "variant", "shower/sparks").role, Roles { gameplay: 0.0, identity: 0.5, cosmetic: 0.5 }, "set outright, above the cap");
    assert_eq!(layer(&library, "variant", "shower/lamp").role, Roles::of(Role::Cosmetic), "the rest capped");
    // Through a use of a use: the inner use's name stands for all it brought, and the longest name wins.
    let outer = r#"{ "duration": 3, "size": 2, "layers": [
        { "use": "variant", "name": "v", "roles": { "shower": "identity", "shower/lamp": "gameplay" } } ] }"#;
    let library = parse_effects(&[("shower", SHOWER), ("variant", variant), ("outer", outer)]).unwrap();
    assert_eq!(layer(&library, "outer", "v/shower/ring").role, Roles::of(Role::Identity));
    assert_eq!(layer(&library, "outer", "v/shower/sparks").role, Roles::of(Role::Identity));
    assert_eq!(layer(&library, "outer", "v/shower/lamp").role, Roles::of(Role::Gameplay));
    // A short variant of a part with nothing for play fails lint until it says what is.
    let part = r#"{ "part": true, "duration": 1, "layers": [
        { "name": "core", "kind": "sprites", "sprite": "glow", "spawn": { "burst": 1 }, "life": 0.5, "alpha": [1, 0], "glow": 1 },
        { "name": "dust", "role": "cosmetic", "kind": "sprites", "sprite": "puff", "spawn": { "burst": 4 }, "life": 1, "alpha": [0.5, 0],
          "size_random": [0.8, 1.2] } ] }"#;
    let lint_of = |short: &str| {
        let library = parse_effects(&[("part", part), ("short", short)]).unwrap();
        lint(&library, library.id("short").unwrap()).into_iter().map(|f| f.code).collect::<Vec<_>>()
    };
    assert_eq!(lint_of(r#"{ "duration": 1, "layers": [ { "use": "part" } ] }"#), ["no-gameplay"]);
    assert_eq!(lint_of(r#"{ "duration": 1, "layers": [ { "use": "part", "roles": { "core": "gameplay" } } ] }"#), [] as [&str; 0]);
    for (roles, says) in [
        (r#"{ "rng": "gameplay" }"#, "layer `shower`: `roles`: no layer of `shower` `rng`: did you mean `ring`?"),
        (r#"{ "ring": "gamplay" }"#, "layer `shower`: `roles`: `ring`: no role `gamplay`: did you mean `gameplay`?"),
        (r#""gameplay""#, "layer `shower`: `roles` is an object"),
    ] {
        let bad = format!(r#"{{ "duration": 2, "layers": [ {{ "use": "shower", "roles": {roles} }} ] }}"#);
        let error = parse_effects(&[("shower", SHOWER), ("variant", &bad)]).err().unwrap();
        assert!(error.contains(says), "{error}\n  should say: {says}");
    }
}

#[test]
fn a_field_that_does_nothing_as_the_layer_is_is_found_by_name() {
    let effect = format!(
        r#"{{ "duration": 1, "layers": [
        {{ "name": "glint", "role": "gameplay", "kind": "sprites", "sprite": "glow", "end": 0.05, "spawn": {{ "burst": 1 }}, "life": 0.08,
          "alpha": [1, 0], "glow": 1, "soft": 0.2, "lit": 1, "erosion": [0, 1], "frames": 30, "ramp": "fire", "stretch": 0.1 }},
        {{ "name": "book", "kind": "sprites", "book": "fire_loop", "ramp": "fire", "spawn": {{ "burst": 1 }}, "life": 1,
          "alpha": [1, 0], "param": 0.4, "shape": {{ "kind": "cone", "angle": 20, "radius": 2 }},
          "velocity": {{ "direction": "up", "spread": 10 }} }},
        {{ "name": "tongue", "kind": "sprites", "sprite": "flame", "spawn": {{ "burst": 1 }}, "life": 1, "alpha": [1, 0],
          "stretch": 0.2, "param": 0.5 }},
        {{ "name": "beam", "kind": "ribbon", "source": "line", "to": [0, 0, 4], "length": 4, "amplitude": 0.5, "end": 0.5,
          "material": {MATERIAL} }},
        {{ "name": "front", "kind": "mesh", "shape": "sphere", "params": [1, 0, 0, 0], "distort": 0.3, "color": [1, 0, 0],
          "material": {{ "texture": "noise", "ramp": "fire", "intensity": 3 }} }},
        {{ "name": "cloud", "role": "cosmetic", "kind": "volume", "shape": "ball", "ramp": "fire", "heat": 0.8 }},
        {{ "name": "sound", "kind": "sprites", "sprite": "spark", "end": 0.05, "spawn": {{ "burst": 3 }}, "life": 1, "alpha": [1, 0],
          "stretch": 0.1, "shape": {{ "kind": "sphere", "radius": 1, "surface": true }}, "velocity": {{ "speed": 2, "spread": 10 }} }}
      ] }}"#
    );
    let library = parse_effects(&[("effect", &effect)]).unwrap();
    let findings = lint(&library, library.id("effect").unwrap());
    let fields = |layer: &str| {
        let finding = findings.iter().find(|f| f.code == "ignored-field" && f.layer.as_deref() == Some(layer)).unwrap_or_else(|| panic!("nothing found in `{layer}`"));
        assert_eq!(finding.severity, Severity::Warn);
        // Each field is named in backticks, followed by why in brackets.
        finding.message.split("; ").map(|part| part.split('`').nth(if part.starts_with("it writes") { 1 } else { 1 }).unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(fields("glint"), ["ramp", "erosion", "frames", "lit", "soft", "stretch"]);
    assert_eq!(fields("book"), ["param", "shape.radius", "velocity.direction", "velocity.spread"]);
    assert_eq!(fields("tongue"), ["stretch", "param"]);
    assert_eq!(fields("beam"), ["amplitude", "length"]);
    assert_eq!(fields("front"), ["params", "color", "material.ramp", "material.intensity"]);
    assert_eq!(fields("cloud"), ["ramp", "heat"]);
    assert!(!findings.iter().any(|f| f.layer.as_deref() == Some("sound")), "a layer whose every field is read");
    // A flipbook baked with no emission has nothing for a ramp or a glow to draw, and counts as no fire.
    let cold = BOOK.replace(r#""loop": true,"#, r#""loop": true, "emissive": false,"#);
    let smoke = r#"{ "duration": 1, "layers": [ { "name": "smoke", "role": "gameplay", "kind": "sprites", "book": "fire_loop",
        "ramp": "fire", "glow": 5, "spawn": { "burst": 1 }, "life": 1, "alpha": [1, 0] } ] }"#;
    let of = |book: &str| {
        let library = Library::parse(&Sources { textures: vec![("fire_loop", book.as_bytes())], ramps: RAMPS.as_bytes(), effects: vec![("smoke", smoke.as_bytes())], debris: Vec::new() }).unwrap();
        lint(&library, library.id("smoke").unwrap()).into_iter().map(|f| f.code).collect::<Vec<_>>()
    };
    assert_eq!(of(BOOK), ["no-light", "too-bright"], "fire: its glow is read");
    assert_eq!(of(&cold), ["ignored-field"], "smoke alone: neither");
    // Water (a liquid book) gives off no light either: it is shaded by its normals.
    let water = BOOK.replace(r#""kind": "flipbook","#, r#""kind": "liquid","#);
    assert_eq!(of(&water), ["ignored-field"], "water: neither");
    let library = Library::parse(&Sources { textures: vec![("fire_loop", water.as_bytes())], ramps: RAMPS.as_bytes(), effects: Vec::new(), debris: Vec::new() }).unwrap();
    assert!(library.books[0].liquid && !library.books[0].looped == !BOOK.contains(r#""loop": true"#) && !library.textures[0].emissive);
    assert_eq!(findings.iter().filter(|f| f.code == "ignored-field").count(), 6, "one finding a layer");
    let glint = findings.iter().find(|f| f.layer.as_deref() == Some("glint")).unwrap();
    assert!(glint.message.contains("`soft` (it says how far in front of the scene a flipbook fades in"), "{}", glint.message);
}

/// A film played over a life opens where its texture says, and still ends on its last frame.
#[test]
fn a_film_opens_as_far_in_as_its_texture_says() {
    let puff = r#"{ "duration": 1, "layers": [ { "name": "smoke", "role": "gameplay", "kind": "sprites", "book": "fire_loop",
        "end": 0.01, "spawn": { "burst": 1 }, "life": 1, "alpha": 1 } ] }"#;
    let film = BOOK.replace(r#""loop": true,"#, r#""loop": false, "opens": 0.25,"#);
    let parsed = |book: &str| {
        Library::parse(&Sources { textures: vec![("fire_loop", book.as_bytes())], ramps: RAMPS.as_bytes(), effects: vec![("puff", puff.as_bytes())], debris: Vec::new() })
    };
    let library = parsed(&film).unwrap();
    let frame = |age: f32| play_at(&library, "puff", age, Quality::High, |_, _| ()).sprites[0].frame;
    assert!((frame(0.0) - 16.0).abs() < 1e-3 && (frame(0.999) - 63.0).abs() < 0.1, "{} {}", frame(0.0), frame(0.999));
    assert!(parsed(&film.replace("false", "true")).is_err(), "a loop has no opening to skip");
}

#[test]
fn a_texture_and_a_ramp_say_what_they_are_for() {
    let book = BOOK.replace(r#""kind": "flipbook","#, r#""kind": "flipbook", "about": "A looping fire: a torch's flame.","#);
    let ramps = br##"{ "fire": { "about": "A wood fire.", "stops": [[0, "#000"], [1, [6, 5, 4]]] }, "plain": [[0, [0, 0, 0]], [1, [1, 1, 1]]] }"##;
    let library = Library::parse(&Sources { textures: vec![("fire_loop", book.as_bytes()), ("noise", NOISE.as_bytes())], ramps, effects: Vec::new(), debris: Vec::new() }).unwrap();
    assert_eq!((library.textures[0].about.as_str(), library.textures[1].about.as_str()), ("A looping fire: a torch's flame.", ""));
    assert_eq!(library.ramps.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["fire", "plain"]);
    assert_eq!(library.ramp_about, ["A wood fire.", ""]);
    assert_eq!(library.ramp_stops[0], [(0.0, [0.0; 3]), (1.0, [6.0, 5.0, 4.0])], "its stops as a bare list's are");
    let misspelt = br#"{ "fire": { "abuot": "A wood fire.", "stops": [[0, [0, 0, 0]]] } }"#;
    let error = Library::parse(&Sources { ramps: misspelt, ..Sources::default() }).err().unwrap();
    assert!(error.contains("vfx ramps") && error.contains("no field `abuot`: did you mean `about`?"), "{error}");
}

const PIECE: &str = r#"{ "scan": "rock.glb", "size": [1.0, 0.5, 0.8], "centre": [0.0, 0.25, 0.0], "radius": 0.6, "triangles": [400, 120] }"#;
const RUBBLE: &str = r#"{ "duration": 4, "layers": [
  { "name": "rocks", "role": { "gameplay": 1, "cosmetic": 3 }, "kind": "debris", "pieces": ["rock"],
    "spawn": { "burst": 24 }, "life": 3.5, "size": [0.1, 0.25], "shape": { "kind": "disc", "radius": 0.4 },
    "velocity": { "speed": [3, 6], "direction": "up", "spread": 50 }, "fade": 0.5, "glow": [3, 0, 0] } ] }"#;

fn rubble() -> Library {
    Library::parse(&Sources {
        effects: vec![("rubble", RUBBLE.as_bytes())],
        debris: vec![("rock", PIECE.as_bytes())],
        ramps: RAMPS.as_bytes(),
        ..Default::default()
    })
    .unwrap()
}

fn thrown(library: &Library, age: f32, quality: Quality) -> Output {
    let mut out = Output::default();
    let instance = Instance {
        ground: Some(&|_, _| 0.0),
        ..Instance::at(library.id("rubble").unwrap(), 3, age, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0])
    };
    play(library, &instance, quality, &mut out);
    out
}

/// A debris layer's pieces fly up, land and stay on the ground, are thinned by quality as
/// particles are, coarser at the lowest, glow while hot, and are gone at the end of their lives.
#[test]
fn debris_flies_lands_rests_and_goes() {
    let library = rubble();
    let early = thrown(&library, 0.15, Quality::Max);
    assert_eq!(early.debris.len(), 24);
    assert!(early.debris.iter().all(|d| d.instance.transform[3][1] > 0.05), "thrown up off the ground");
    assert!(early.debris.iter().all(|d| d.instance.transform[2][3] > 1.0), "hot as it leaves");
    assert_eq!(early.debris[0].level, 0);
    // Resting: its pieces lie on the ground (their own origin, the foot of their scan, on it),
    // cold, and the same a moment later.
    let resting = thrown(&library, 2.6, Quality::Max);
    let later = thrown(&library, 2.8, Quality::Max);
    for (a, b) in resting.debris.iter().zip(&later.debris) {
        assert!(a.instance.transform[3][1].abs() < 0.02, "not on the ground: {:?}", a.instance.transform[3]);
        assert!(a.instance.transform[1][1] > 0.0, "upside down");
        assert_eq!(a.instance.transform, b.instance.transform);
    }
    // Played again, the same.
    assert_eq!(thrown(&library, 1.1, Quality::Max).debris, thrown(&library, 1.1, Quality::Max).debris);
    // Fewer at the lowest quality (its cosmetic share gone), its coarser level.
    let low = thrown(&library, 0.15, Quality::Low);
    assert!(low.debris.len() < 24 && !low.debris.is_empty());
    assert!(low.debris.iter().all(|d| d.level == 1));
    // Sinking into the ground as it dies, then gone.
    let dying = thrown(&library, 3.4, Quality::Max);
    assert!(dying.debris.iter().all(|d| d.instance.transform[3][1] < 0.0));
    assert!(thrown(&library, 3.55, Quality::Max).debris.is_empty());
    // Its cost counts its pieces and their triangles.
    let camera = integra_render::Camera {
        eye: [0.0, 2.0, 6.0],
        target: [0.0, 0.5, 0.0],
        fov_y: 0.8,
        near: 0.05,
        far: 100.0,
        up: integra_render::Camera::UP,
    };
    let cost = measure(&early, &camera, 16.0 / 9.0);
    assert_eq!((cost.debris, cost.triangles), (24, 24 * 400));
}

#[test]
fn debris_is_told_what_is_wrong_with_it() {
    let bad = RUBBLE.replace("\"pieces\": [\"rock\"]", "\"pieces\": [\"rokc\"]");
    let error = Library::parse(&Sources {
        effects: vec![("rubble", bad.as_bytes())],
        debris: vec![("rock", PIECE.as_bytes())],
        ramps: RAMPS.as_bytes(),
        ..Default::default()
    })
    .err()
    .unwrap();
    assert!(error.contains("rokc") && error.contains("rock"), "{error}");
    let popping = RUBBLE.replace("\"fade\": 0.5", "\"fade\": 0");
    let library = Library::parse(&Sources {
        effects: vec![("rubble", popping.as_bytes())],
        debris: vec![("rock", PIECE.as_bytes())],
        ramps: RAMPS.as_bytes(),
        ..Default::default()
    })
    .unwrap();
    let codes: Vec<&str> = lint(&library, library.id("rubble").unwrap()).iter().map(|f| f.code).collect();
    assert!(codes.contains(&"debris-pop"), "{codes:?}");
}

#[test]
fn debris_is_thrown_no_way_it_has_no_surface_for_and_the_ways_it_is_are_the_ones_named() {
    for way in ["normal", "sideways"] {
        let bad = RUBBLE.replace("\"direction\": \"up\"", &format!("\"direction\": \"{way}\""));
        let error = Library::parse(&Sources {
            effects: vec![("rubble", bad.as_bytes())],
            debris: vec![("rock", PIECE.as_bytes())],
            ramps: RAMPS.as_bytes(),
            ..Default::default()
        })
        .err()
        .unwrap();
        assert_eq!(
            error,
            format!("vfx effect `rubble`: layer `rocks`: no direction `{way}` (outward, random, up, down, forward, back)")
        );
    }
}

/// What is eaten away past the whole of it is gone, and does not come back as the renderer's
/// threshold turns round: handed over as a record, and (thrown from a box) sprite by sprite.
#[test]
fn what_is_eaten_away_past_the_whole_of_it_stays_gone() {
    for shape in ["{}", r#"{ "kind": "box", "size": [1, 1, 1] }"#] {
        let library = parse_effect(
            "it",
            &format!(
                r#"{{ "duration": 2, "layers": [ {{ "name": "smoke", "kind": "sprites", "book": "fire_loop", "ramp": "fire",
                    "spawn": {{ "burst": 3 }}, "life": 2, "size": 0.3, "shape": {shape}, "erosion": [0, 3] }} ] }}"#
            ),
        )
        .unwrap();
        let out = play_at(&library, "it", 1.5, Quality::High, |_, out| out.compact = true);
        assert!(out.sprites.len() + out.emitters.len() > 0, "{shape}");
        assert!(out.sprites.iter().all(|s| s.erosion == 1.0), "{shape}");
        for row in &out.rows {
            assert!(row[8][3] > 0.7 && row[31][3] == 1.0, "{row:?}");
        }
    }
}

/// A rate past counting (as the file writes it, or as its formula makes it, dividing by next to
/// nothing) spawns no more than is ever shown of it, however it is played.
#[test]
fn a_rate_past_counting_spawns_no_more_than_is_ever_shown() {
    let ways = [
        r#""kind": "sprites", "sprite": "spark", "spawn": { "rate": 1e40 }"#,
        r#""kind": "sprites", "sprite": "spark", "spawn": { "rate": "=9 / power" }"#,
        r#""kind": "sprites", "book": "fire_loop", "ramp": "fire", "spawn": { "rate": "=9 / power" }"#,
        r#""kind": "sprites", "sprite": "spark", "simulate": {}, "spawn": { "rate": "=9 / power" }"#,
        r#""kind": "debris", "pieces": ["rock"], "spawn": { "rate": 1e40 }"#,
    ];
    for way in ways {
        let effect = format!(
            r#"{{ "duration": 2, "inputs": {{ "power": {{ "default": 1e-30 }} }},
                "layers": [ {{ "name": "a", {way}, "life": 1, "size": 0.3 }} ] }}"#
        );
        let library = Library::parse(&Sources {
            textures: vec![("fire_loop", BOOK.as_bytes())],
            effects: vec![("it", effect.as_bytes())],
            debris: vec![("rock", PIECE.as_bytes())],
            ramps: RAMPS.as_bytes(),
        })
        .unwrap();
        let out = play_at(&library, "it", 0.5, Quality::High, |_, out| {
            out.compact = true;
            out.simulated = true;
        });
        let records: usize = out.emitters.iter().map(|e| e.rates as usize).sum();
        let drawn = out.particles.len() + out.sprites.len() + out.debris.len() + records;
        assert!(drawn > 0 && drawn <= 4097, "{way}: {drawn}");
    }
}

/// A body: a column of skin a metre tall standing on the origin, its hand a little ball at the top.
struct Column {
    at: [f32; 3],
}

impl Body for Column {
    fn bone(&self, name: &str) -> Option<u32> {
        (name == "hand.r").then_some(1)
    }

    fn surface(&self, pick: [f32; 3], bones: &[u32]) -> Option<([f32; 3], [f32; 3])> {
        let angle = pick[1] * std::f32::consts::TAU;
        let normal = [angle.cos(), 0.0, angle.sin()];
        let height = if bones.is_empty() { pick[0] } else { 1.5 };
        Some(([self.at[0] + normal[0] * 0.2, self.at[1] + height, self.at[2] + normal[2] * 0.2], normal))
    }
}

const BODY_AURA: &str = r#"{ "layers": [
  { "name": "aura", "role": "gameplay", "kind": "sprites", "sprite": "glow", "spawn": { "rate": 200 }, "life": 0.4,
    "shape": { "body": "surface", "radius": 0.05 }, "velocity": { "speed": 0.5 }, "size": 0.04, "color": [0.4, 1, 0.6], "glow": 2, "attached": true },
  { "name": "hands", "role": "gameplay", "kind": "sprites", "sprite": "glow", "spawn": { "rate": 100 }, "life": 0.4,
    "shape": { "body": "bones", "bones": ["hand.r"] }, "size": 0.04, "color": [0.4, 1, 0.6], "glow": 2 } ] }"#;

/// An emitter on a body spawns on its skin (off it by its radius, moving out along its normal),
/// on the bones named where it names them, follows the body where attached, and spawns nothing
/// with no body to spawn on.
#[test]
fn an_emitter_spawns_on_the_body_it_plays_on() {
    let library = Library::parse(&Sources {
        effects: vec![("aura", BODY_AURA.as_bytes())],
        ramps: RAMPS.as_bytes(),
        ..Default::default()
    })
    .unwrap();
    let id = library.id("aura").unwrap();
    let body = Column { at: [3.0, 0.0, 0.0] };
    let mut out = Output::default();
    let instance = Instance { body: Some(&body), ..Instance::at(id, 1, 1.0, [3.0, 0.0, 0.0], [0.0, 0.0, 1.0]) };
    play(&library, &instance, Quality::High, &mut out);
    assert!(out.particles.len() > 80, "{}", out.particles.len());
    for p in &out.particles {
        let off = ((p.center[0] - 3.0).powi(2) + p.center[2].powi(2)).sqrt();
        // The aura its radius off the skin and moving out; what the hands spawn on them.
        let least = if p.center[1] > 1.4 { 0.199 } else { 0.24 };
        assert!(off >= least && off < 0.5, "not just off the skin: {:?}", p.center);
        assert!(p.center[1] >= 0.0 && p.center[1] <= 1.6);
    }
    assert!(out.particles.iter().filter(|p| p.center[1] > 1.4).count() >= 30, "nothing on the hand");
    // The body moved on: the attached aura is on it where it is; what the hands left stays.
    let moved = Column { at: [5.0, 0.0, 0.0] };
    let mut out = Output::default();
    let instance = Instance {
        body: Some(&moved),
        velocity: [2.0, 0.0, 0.0],
        ..Instance::at(id, 1, 1.0, [5.0, 0.0, 0.0], [0.0, 0.0, 1.0])
    };
    play(&library, &instance, Quality::High, &mut out);
    assert!(out.particles.iter().filter(|p| p.center[1] < 1.4).all(|p| (p.center[0] - 5.0).abs() < 0.5));
    assert!(out.particles.iter().filter(|p| p.center[1] > 1.4).any(|p| p.center[0] < 4.75), "left behind as it moved");
    // No body: nothing.
    let mut out = Output::default();
    play(&library, &Instance::at(id, 1, 1.0, [0.0; 3], [0.0, 0.0, 1.0]), Quality::High, &mut out);
    assert!(out.particles.is_empty());
    // A body shape is written whole.
    let bad = BODY_AURA.replace("\"body\": \"bones\", \"bones\"", "\"body\": \"bones\", \"bnoes\"");
    assert!(
        Library::parse(&Sources {
            effects: vec![("aura", bad.as_bytes())],
            ramps: RAMPS.as_bytes(),
            ..Default::default()
        })
        .is_err()
    );
}

#[test]
fn a_wave_rises_and_dips_as_far_as_its_rise_says_and_sways_as_far_whatever_it() {
    let snake = |rise: &str| {
        format!(
            r#"{{ "about": "A serpent", "duration": 1, "layers": [
              {{ "name": "body", "kind": "ribbon", "source": "wave", "length": 0.4, "segments": 32, "amplitude": 0.8,
                "wavelength": 2, "speed": 1.5, {rise} "width": 0.3, "material": {{ "texture": "noise", "ramp": "fire" }} }}
            ] }}"#
        )
    };
    let reach = |rise: &str| -> ([f32; 2], [f32; 2]) {
        let library = parse_effects(&[("snake", &snake(rise))]).unwrap();
        let out = play_at(&library, "snake", 0.5, Quality::High, |i, _| i.velocity = [0.0, 0.0, 10.0]);
        let points = &out.ribbons()[0].points;
        let span = |axis: usize| {
            let (lo, hi) = points
                .iter()
                .fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.position[axis]), hi.max(p.position[axis])));
            [lo, hi]
        };
        (span(0), span(1))
    };
    let flat = reach(r#""rise": 0,"#);
    let tall = reach(r#""rise": 1.2,"#);
    let unsaid = reach("");
    assert!(flat.1[1] - flat.1[0] < 1e-4, "no rise: it sways only side to side ({:?})", flat.1);
    assert_eq!(flat.0, tall.0, "its sway is its amplitude's whatever it rises");
    assert!(tall.1[1] - tall.1[0] > 0.6, "it rises and dips ({:?})", tall.1);
    let some = unsaid.1[1] - unsaid.1[0];
    assert!(some > 0.05 && some < tall.1[1] - tall.1[0], "unsaid: a third of its amplitude or so ({some})");
    let helix = snake(r#""rise": 1,"#).replace(r#""source": "wave""#, r#""source": "helix""#);
    assert!(parse_effects(&[("snake", &helix)]).err().unwrap().contains("only a `wave` has a `rise`"));
}

const SCORCH: &str = r#"{
  "duration": 4,
  "size": 2,
  "layers": [
    { "name": "scorch", "kind": "decal", "mark": "scorch", "start": 0.1, "radius": 1.5,
      "opacity": [0, 1, 1, 0], "glow": [3, 0], "glow_color": [1, 0.3, 0.05] },
    { "name": "scorch disc", "kind": "mesh", "without": "decals", "start": 0.1, "shape": "disc", "upright": true,
      "dimensions": [1.5, 1, 1.5], "alpha": [1, 0],
      "material": { "texture": "noise", "channel": "cells", "ramp": "fire", "edge": 0.9 } },
    { "name": "flash", "role": "gameplay", "kind": "light", "end": 0.3, "intensity": [4, 0], "radius": 6 }
  ]
}"#;

#[test]
fn a_decal_is_laid_on_the_ground_under_it_where_decals_are_drawn_and_its_stand_in_where_not() {
    let library = parse_effects(&[("burn", SCORCH)]).unwrap();
    fn floor(_: f32, _: f32) -> f32 {
        -0.5
    }
    let ground = |i: &mut Instance| i.ground = Some(&floor);
    let plain = play_at(&library, "burn", 1.0, Quality::High, |i, _| ground(i));
    assert_eq!((plain.decals.len(), plain.meshes.len()), (0, 1), "no decals drawn: the stand-in");
    let marked = play_at(&library, "burn", 1.0, Quality::High, |i, o| {
        ground(i);
        o.draws_decals = true;
    });
    assert_eq!((marked.decals.len(), marked.meshes.len()), (1, 0), "with them: the decal, and no stand-in");
    let d = marked.decals[0];
    assert_eq!(d.kind, integra_render::DecalKind::Scorch);
    assert_eq!(d.center, [0.0, -0.5, 0.0], "on the ground under its place");
    assert!((integra_math::vec::length(d.right) - 1.5).abs() < 1e-4 && (integra_math::vec::length(d.up) - 1.5).abs() < 1e-4);
    let normal = integra_math::vec::normalize_or_zero(integra_math::vec::cross(d.right, d.up));
    assert!(near(normal, [0.0, 1.0, 0.0], 1e-4), "lying face up: {normal:?}");
    // Its window's curves: opacity coming in (a quarter of the way through), glow falling as it cools.
    assert!(d.opacity > 0.6 && d.opacity < 0.75 && d.glow[0] > 0.0 && d.glow[0] < 3.0, "{d:?}");
    // Turned by its seed: two instances alike lie turned apart.
    let other = play_at(&library, "burn", 1.0, Quality::High, |i, o| {
        ground(i);
        i.seed = 99;
        o.draws_decals = true;
    });
    assert!(!near(other.decals[0].right, d.right, 1e-3), "turned apart");
    // Twice as big, twice as wide; no ground given, its own (the origin's height).
    let big = play_at(&library, "burn", 1.0, Quality::High, |i, o| {
        i.scale = 2.0;
        o.draws_decals = true;
    });
    assert!((integra_math::vec::length(big.decals[0].right) - 3.0).abs() < 1e-3 && big.decals[0].center[1] == 0.0);
    // A burst high over the ground leaves no mark.
    let high = play_at(&library, "burn", 1.0, Quality::High, |i, o| {
        ground(i);
        i.origin = [0.0, 30.0, 0.0];
        o.draws_decals = true;
    });
    assert!(high.decals.is_empty(), "too far over the ground");
    // Counted, and held to a budget.
    let camera = integra_render::Camera { eye: [0.0, 3.0, 6.0], target: [0.0; 3], fov_y: 0.8, near: 0.1, far: 100.0, up: integra_render::Camera::UP };
    assert_eq!(measure(&marked, &camera, 1.6).decals, 1);
    assert!(Budget::of(Quality::Low).decals >= 1);
}

#[test]
fn a_decal_needs_a_stand_in_and_its_errors_say_what_was_meant() {
    let codes = |json: &str| found(json).into_iter().filter(|f| f.0.ends_with("stand-in")).collect::<Vec<_>>();
    assert_eq!(codes(SCORCH), []);
    let bare = SCORCH.replace(r#""without": "decals", "#, "");
    assert_eq!(codes(&bare), [("decal-no-stand-in", "scorch".to_string())]);
    assert_eq!(codes(&bare.replace(r#""name": "scorch", "#, r#""name": "scorch", "role": "cosmetic", "#)), []);
    // Frost gives off no light: a glow written on it does nothing.
    let frost = SCORCH.replace(r#""mark": "scorch""#, r#""mark": "frost""#);
    assert!(found(&frost).iter().any(|f| f.0 == "ignored-field" && f.1 == "scorch"), "{:?}", found(&frost));
    for (from, to, says) in [
        (r#""mark": "scorch""#, r#""mark": "scorched""#, "layer `scorch`: no mark `scorched`: did you mean `scorch`?"),
        (r#""kind": "decal", "#, r#""kind": "decal", "without": "decals", "#, "layer `scorch`: a decal drawn `without` decals is never drawn"),
        (r#""radius": 1.5,"#, r#""radius": 1.5, "glow_colour": 1,"#, "glow_color"),
    ] {
        let error = parse_effects(&[("burn", &SCORCH.replace(from, to))]).err().unwrap();
        assert!(error.contains(says), "{error}\n  should say: {says}");
    }
}

#[test]
fn a_lit_material_says_how_lit_it_is_and_its_relief_and_unlit_is_as_before() {
    let shell = |material: &str| {
        format!(
            r#"{{ "duration": 1, "layers": [ {{ "name": "shell", "kind": "mesh", "shape": "sphere", "material": {{ "texture": "noise", "channel": "cells", "ramp": "fire"{material} }} }} ] }}"#
        )
    };
    let library = parse_effects(&[("plain", &shell("")), ("rock", &shell(r#", "lit": 1, "relief": 0.1, "opacity": 1"#))]).unwrap();
    let What::Mesh(plain) = &layer(&library, "plain", "shell").what else { panic!() };
    let What::Mesh(rock) = &layer(&library, "rock", "shell").what else { panic!() };
    assert_eq!(plain.material.light, [0.0; 4], "unlit by default: today's look");
    assert_eq!(rock.material.light, [1.0, 0.1, 0.0, 0.0]);
    assert!(parse_effects(&[("bad", &shell(r#", "lit": 2"#))]).err().unwrap().contains("`lit` is a share"));
    // A relief with nothing lit does nothing; a lit body added to what is behind it reads as a glow.
    assert!(found(&shell(r#", "relief": 0.1"#)).iter().any(|f| f.0 == "ignored-field"));
    assert!(found(&shell(r#", "lit": 1"#)).iter().any(|f| f.0 == "lit-additive"));
    assert!(!found(&shell(r#", "lit": 1, "opacity": 0.9"#)).iter().any(|f| f.0 == "lit-additive"));
}

/// A colour input (`"$tint"`) colours what names it by what the player hands over, its default
/// where it hands nothing; a fixed colour and a gain (`"$tint*2"`) are times it.
#[test]
fn a_colour_input_colours_what_names_it_as_the_player_hands_it_over() {
    let stars = r##"{ "duration": 2, "inputs": { "tint": { "default": "#ffffff", "about": "the shell's colour" } }, "layers": [
        { "name": "stars", "kind": "sprites", "sprite": "glow", "spawn": { "burst": 1 }, "life": 2, "color": ["#ffffff", "$tint", "$tint*2"] },
        { "name": "smoke", "kind": "sprites", "book": "fire_loop", "spawn": { "burst": 1 }, "life": 2, "color": ["$tint*0.5", [0.1, 0.1, 0.1]] },
        { "name": "streak", "kind": "ribbon", "length": 0.4, "color": "$tint", "material": { "texture": "noise", "ramp": "fire" } },
        { "name": "light", "kind": "light", "color": "$tint*3", "intensity": 2, "radius": 6 } ] }"##;
    let library = parse_effects(&[("stars", stars)]).unwrap();
    let red = [1.0, 0.1, 0.05];
    let play = |age: f32, inputs: Inputs| {
        play_at(&library, "stars", age, Quality::High, |i, o| {
            i.inputs = inputs;
            i.velocity = [0.0, 0.0, 4.0];
            o.compact = true;
        })
    };
    let given = play(1.0, Inputs::NONE.color("tint", red));
    assert!(near(given.particles[0].color, red, 1e-5), "{:?}", given.particles[0].color);
    assert!(near(play(2.0, Inputs::NONE.color("tint", red)).particles[0].color, [2.0, 0.2, 0.1], 1e-5));
    assert!(near(play(0.0, Inputs::NONE.color("tint", red)).particles[0].color, [1.0; 3], 1e-5), "white before it");
    assert!(near(play(1.0, Inputs::NONE).particles[0].color, [1.0; 3], 1e-5), "its default where none is handed over");
    assert!(near(given.emitters[0].color, [0.5, 0.05, 0.025], 1e-5), "a flipbook's albedo");
    assert!(near(given.lights[0].color, [3.0, 0.3, 0.15], 1e-5));
    let ribbon = given.ribbons()[0].points[0].color;
    assert!(near([ribbon[0], ribbon[1], ribbon[2]], red, 1e-5));
    // What it names must be a colour input of the effect.
    let wrong = |color: &str, inputs: &str| {
        let file = format!(r#"{{ "duration": 1, "inputs": {inputs}, "layers": [ {{ "name": "dot", "kind": "sprites", "sprite": "glow",
            "spawn": {{ "burst": 1 }}, "life": 1, "color": "{color}" }} ] }}"#);
        parse_effects(&[("dot", &file)]).err().unwrap()
    };
    assert!(wrong("$tnit", r##"{ "tint": "#fff" }"##).contains("did you mean `tint`"));
    assert!(wrong("$heat", r#"{ "heat": 1 }"#).contains("is a number input"));
}

/// A number input named in an `"=..."` (a layer's `intensity` or `scale`, an emitter's
/// `spawn.rate`) is worked out as each instance plays: params put in when the file is read, the
/// input as the player hands it over; what it costs is held to the dearest it may be.
#[test]
fn a_number_input_drives_a_layers_formulas_as_it_plays() {
    let channel = r#"{ "duration": 4, "params": { "most": 20 }, "inputs": { "progress": { "default": 0, "range": [0, 1] } }, "layers": [
        { "name": "sparks", "kind": "sprites", "sprite": "spark", "spawn": { "rate": "=most * progress" }, "life": 4, "size": 0.05,
          "intensity": "=0.25 + 0.75 * progress" },
        { "name": "flare", "kind": "light", "intensity": "=3 * progress", "radius": 4 },
        { "name": "ring", "kind": "mesh", "shape": "disc", "scale": "=1 + progress",
          "material": { "texture": "noise", "ramp": "fire" } } ] }"#;
    let library = parse_effects(&[("channel", channel)]).unwrap();
    let flat = &library.effect(library.id("channel").unwrap()).flat;
    assert_eq!(flat["layers"][0]["spawn"]["rate"], "=(20 * progress)", "its param put in: {flat}");
    let at = |progress: f32| play_at(&library, "channel", 2.0, Quality::High, |i, _| i.inputs = Inputs::NONE.number("progress", progress));
    let (none, half, full) = (at(0.0), at(0.5), at(1.0));
    assert!(none.particles.is_empty() && none.lights.is_empty() && !none.meshes.is_empty(), "nothing spawned, no flare");
    assert!((full.particles.len() as f32 - 40.0).abs() <= 2.0, "{}", full.particles.len());
    assert!((half.particles.len() as f32 - 20.0).abs() <= 2.0, "{}", half.particles.len());
    assert!((half.lights[0].intensity - 1.5).abs() < 1e-5);
    let size = |out: &Output| integra_math::vec::length([out.meshes[0].transform[0][0], out.meshes[0].transform[0][1], out.meshes[0].transform[0][2]]);
    assert!((size(&full) / size(&none) - 2.0).abs() < 1e-4);
    // Its cost is held to its dearest: progress at the top of its range.
    let dearest = crate::bake(&library, library.id("channel").unwrap(), Quality::High, Draws::default()).most.all();
    assert!(dearest.lights >= 1 && dearest.particles >= 38, "{dearest:?}");
    // A formula names number inputs the effect declares.
    let bad = channel.replace("=most * progress", "=most * progres");
    assert!(parse_effects(&[("channel", &bad)]).err().unwrap().contains("did you mean `progress`"));
}

/// A part's inputs are the effect's that uses it, named alike; a `use`'s `intensity` multiplies a
/// formula as it would a number.
#[test]
fn a_parts_inputs_are_handed_over_through_the_effect_using_it() {
    let part = r#"{ "duration": 2, "part": true, "inputs": { "progress": 1 }, "layers": [
        { "name": "flare", "kind": "light", "intensity": "=2 * progress", "radius": 4 } ] }"#;
    let whole = r#"{ "duration": 2, "layers": [ { "use": "part", "intensity": 3 } ] }"#;
    let library = parse_effects(&[("part", part), ("whole", whole)]).unwrap();
    let effect = library.effect(library.id("whole").unwrap());
    assert_eq!(effect.inputs.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), vec!["progress"]);
    let out = play_at(&library, "whole", 1.0, Quality::High, |i, _| i.inputs = Inputs::NONE.number("progress", 0.5));
    assert!((out.lights[0].intensity - 3.0).abs() < 1e-5, "{}", out.lights[0].intensity);
}

/// Particles whose air moves with the wind lean and drift downwind by their drag, exactly as a
/// record and the closed form both carry them; those with no drag or no share of it do not.
#[test]
fn the_wind_carries_what_its_drag_couples_to_the_air() {
    let smoke = r#"{ "duration": 6, "layers": [
        { "name": "puffs", "kind": "sprites", "sprite": "puff", "spawn": { "burst": 1 }, "life": 6, "drag": 1.5, "wind": 1 },
        { "name": "still", "kind": "sprites", "sprite": "puff", "spawn": { "burst": 1 }, "life": 6, "drag": 1.5 },
        { "name": "books", "kind": "sprites", "book": "fire_loop", "spawn": { "burst": 1 }, "life": 6, "drag": 1.5, "wind": 0.5 } ] }"#;
    let library = parse_effects(&[("smoke", smoke)]).unwrap();
    let wind = [4.0, 0.0, 0.0];
    let out = play_at(&library, "smoke", 5.0, Quality::High, |i, _| i.wind = wind);
    let x = |p: &integra_render::Particle| p.center[0];
    let moved: Vec<f32> = out.particles.iter().map(x).collect();
    // Drag 1.5 towards 4 m/s from rest: 4 * (5 - (1 - e^-7.5) / 1.5) metres downwind.
    let expected = 4.0 * (5.0 - (1.0 - (-7.5f32).exp()) / 1.5);
    assert!(moved.iter().any(|m| (m - expected).abs() < 1e-3), "{moved:?} vs {expected}");
    assert!(moved.iter().any(|m| m.abs() < 1e-5), "the layer with no wind stays: {moved:?}");
    // The book's record carries it as gravity of drag * share * wind.
    let compact = play_at(&library, "smoke", 5.0, Quality::High, |i, o| {
        i.wind = wind;
        o.compact = true;
    });
    assert!(near(compact.emitters[0].gravity, [3.0, 0.0, 0.0], 1e-6), "{:?}", compact.emitters[0].gravity);
    // No drag: the file is told the wind does nothing.
    let lifeless = smoke.replace(r#""drag": 1.5, "wind": 1"#, r#""wind": 1"#);
    let library = parse_effects(&[("smoke", &lifeless)]).unwrap();
    let findings = crate::lint(&library, library.id("smoke").unwrap());
    assert!(findings.iter().any(|f| f.code == "ignored-field" && f.message.contains("`wind`")), "{findings:?}");
}

/// A box spawns through its size in the effect's frame (on its faces with `surface`), a path
/// along where the origin was; both are expanded here, a flipbook's too.
#[test]
fn a_box_and_a_path_spawn_where_they_say() {
    let shapes = r#"{ "duration": 2, "layers": [
        { "name": "floor", "kind": "sprites", "sprite": "glow", "spawn": { "burst": 200 }, "life": 2, "shape": { "kind": "box", "size": [4, 0, 2] } },
        { "name": "walls", "kind": "sprites", "sprite": "glow", "spawn": { "burst": 200 }, "life": 2, "shape": { "kind": "box", "size": [2, 2, 2], "surface": true } },
        { "name": "trail", "kind": "sprites", "sprite": "spark", "spawn": { "burst": 100 }, "life": 2, "shape": { "kind": "path", "length": 1 } },
        { "name": "sheet", "kind": "sprites", "book": "fire_loop", "spawn": { "burst": 50 }, "life": 2, "shape": { "kind": "box", "size": [3, 2, 0] } } ] }"#;
    let library = parse_effects(&[("shapes", shapes)]).unwrap();
    let only = |index: usize, set: &dyn Fn(&mut Instance)| {
        play_at(&library, "shapes", 1.0, Quality::High, |i, o| {
            set(i);
            o.only = Some(index);
            o.compact = true;
        })
    };
    // Facing +x: the box's across is the world's z.
    let floor = only(0, &|i| i.forward = [1.0, 0.0, 0.0]);
    assert_eq!(floor.particles.len(), 200);
    assert!(floor.particles.iter().all(|p| p.center[1].abs() < 1e-5 && p.center[2].abs() <= 2.0 + 1e-4 && p.center[0].abs() <= 1.0 + 1e-4));
    assert!(floor.particles.iter().any(|p| p.center[2].abs() > 1.5), "it reaches out across");
    let walls = only(1, &|_| {});
    assert!(walls.particles.iter().all(|p| p.center.iter().any(|c| (c.abs() - 1.0).abs() < 1e-4)), "on its faces");
    // Moving at 6 m/s along +z for a second: laid along the last metres it came.
    let trail = only(2, &|i| i.velocity = [0.0, 0.0, 6.0]);
    let zs: Vec<f32> = trail.particles.iter().map(|p| p.center[2]).collect();
    assert!(zs.iter().all(|z| (-6.0 - 1e-3..=1e-3).contains(z)) && zs.iter().any(|z| *z < -4.0), "{zs:?}");
    let sheet = only(3, &|_| {});
    assert!(sheet.emitters.is_empty() && sheet.sprites.len() == 50, "a flipbook through a box is expanded here");
    assert!(sheet.sprites.iter().all(|s| s.position[2].abs() < 1e-5));
    // A size is a box's.
    let wrong = shapes.replace(r#""kind": "path", "length": 1"#, r#""kind": "point", "size": [1, 1, 1]"#);
    assert!(parse_effects(&[("shapes", &wrong)]).err().unwrap().contains("only a `box` shape has a `size`"));
}

/// A sphere's burst laid `even`ly has no clumps: its nearest two are far further apart than a
/// burst at random's, and it stays on the sphere.
#[test]
fn an_even_burst_lies_evenly_over_its_sphere() {
    let stars = |even: bool| {
        format!(
            r#"{{ "duration": 1, "layers": [ {{ "name": "stars", "kind": "sprites", "sprite": "glow", "spawn": {{ "burst": 120 }}, "life": 1,
            "shape": {{ "kind": "sphere", "radius": 10, "surface": true, "even": {even} }} }} ] }}"#
        )
    };
    let nearest = |even: bool| {
        let library = parse_effects(&[("stars", &stars(even))]).unwrap();
        let out = play_at(&library, "stars", 0.5, Quality::High, |_, _| {});
        let at: Vec<[f32; 3]> = out.particles.iter().map(|p| p.center).collect();
        assert_eq!(at.len(), 120);
        assert!(at.iter().all(|p| (integra_math::vec::length(*p) - 10.0).abs() < 1e-3));
        let mut least = f32::MAX;
        for (i, a) in at.iter().enumerate() {
            for b in &at[i + 1..] {
                least = least.min(integra_math::vec::distance(*a, *b));
            }
        }
        least
    };
    let (even, random) = (nearest(true), nearest(false));
    assert!(even > 2.0 && even > random * 3.0, "nearest two {even} m apart laid evenly, {random} m at random");
    let wrong = stars(true).replace(r#""kind": "sphere""#, r#""kind": "disc""#);
    assert!(parse_effects(&[("stars", &wrong)]).err().unwrap().contains("only a `sphere` is laid"));
}

/// "Reduce flashing" holds an effect's lights near their light over a third of a second round
/// them: a bolt's strokes and a lantern's flicker swing a share as far, about as much light
/// overall; a light lit steadily is as it was.
#[test]
fn reduce_flashing_steadies_an_effects_lights_and_leaves_a_steady_one() {
    let light = |layer: &str| format!(r#"{{ "duration": 2.6, "size": 1, "layers": [ {{ "name": "light", "role": "gameplay", "kind": "light", "radius": 5, {layer} }} ] }}"#);
    // A bolt's: struck at once and flickering down through its strokes.
    let bolt = light(r#""intensity": { "keys": [[0, 70], [0.12, 60], [0.16, 18], [0.21, 55], [0.27, 14], [0.32, 34], [0.42, 8], [1, 0]] }"#);
    let (glow, lantern) = (light(r#""intensity": 5"#), light(r#""intensity": 3, "flicker": 0.8"#));
    let library = parse_effects(&[("bolt", &bolt), ("glow", &glow), ("lantern", &lantern)]).unwrap();
    // Its light every 1/120 s over its life.
    let lit = |name: &str, reduce: Option<f32>| -> Vec<f32> {
        (0..312)
            .map(|k| {
                let out = play_at(&library, name, k as f32 / 120.0, Quality::High, |_, out| out.reduce_flashing = reduce);
                out.lights.first().map_or(0.0, |l| l.intensity)
            })
            .collect()
    };
    let swing = |v: &[f32]| v.iter().copied().fold(f32::MIN, f32::max) - v.iter().copied().fold(f32::MAX, f32::min);
    let sum = |v: &[f32]| v.iter().sum::<f32>();
    // How far it moves, up and down, all told: what a flicker is.
    let moves = |v: &[f32]| v.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>();
    let (full, soft) = (lit("bolt", None), lit("bolt", Some(0.35)));
    assert!(moves(&soft[30..132]) < 0.6 * moves(&full[30..132]), "its strokes steadier: {} against {}", moves(&soft[30..132]), moves(&full[30..132]));
    assert!(soft[0] < 0.85 * full[0], "its first stroke softer: {} against {}", soft[0], full[0]);
    assert!((sum(&soft) / sum(&full) - 1.0).abs() < 0.15, "about as much light: {} against {}", sum(&soft), sum(&full));
    let (full, soft) = (lit("lantern", None), lit("lantern", Some(0.35)));
    assert!(swing(&soft[60..300]) < 0.6 * swing(&full[60..300]), "a flicker steadier: {} against {}", swing(&soft[60..300]), swing(&full[60..300]));
    // Lit steadily (once a third of a second of its window is all lit), as it was.
    let (full, soft) = (lit("glow", None), lit("glow", Some(0.35)));
    for (a, b) in full[30..280].iter().zip(&soft[30..280]) {
        assert!((a - b).abs() < 1e-4, "a steady glow as it was: {b} against {a}");
    }
}

/// `HOST` with its visual target written in: `target` is the fields to add after its `size`.
fn targeted(target: &str) -> Result<Library, String> {
    parse_effects(&[("shower", SHOWER), ("host", &HOST.replace(r#""size": 6,"#, &format!(r#""size": 6, {target},"#)))])
}

#[test]
fn a_beat_names_layers_and_uses_and_its_rivals_are_every_other_layer_unless_it_says() {
    let library = targeted(
        r#""beats": [ { "name": "shower", "lead": ["shower"], "start": 0.5, "end": 1.2 },
                      { "lead": ["shower/sparks"], "over": ["late"], "by": "light" } ],
           "low": ["shower/sparks", "own"], "reference": "references/sparks.mp4""#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let effect = library.effect(library.id("host").unwrap());
    let places = |names: &[&str]| names.iter().map(|n| effect.layers.iter().position(|l| l.name == *n).unwrap()).collect::<Vec<_>>();
    let [shower, second] = &effect.beats[..] else { panic!("two beats: {:?}", effect.beats) };
    assert_eq!(shower.lead, places(&["shower/sparks", "shower/ring", "shower/lamp"]), "a `use`'s name is every layer it brought");
    assert_eq!(shower.over, places(&["late/sparks", "late/lamp", "own"]), "no `over`: every other layer");
    assert!(shower.over_names.is_empty());
    assert_eq!((shower.start, shower.end, shower.by), (0.5, 1.2, Measure::Body));
    assert_eq!(second.name, "beat 2", "an unnamed beat is called by its place");
    assert_eq!((second.lead.clone(), second.over.clone()), (places(&["shower/sparks"]), places(&["late/sparks", "late/lamp"])));
    assert_eq!((second.start, second.end, second.by), (0.0, 2.0, Measure::Light), "its window defaults to the effect's");
    assert_eq!(effect.low.iter().map(|k| (k.name.as_str(), k.layers.clone())).collect::<Vec<_>>(), [
        ("shower/sparks", places(&["shower/sparks"])),
        ("own", places(&["own"])),
    ]);
    assert_eq!(effect.reference.as_deref(), Some("references/sparks.mp4"));
    // What it shows over: its window, and what its emitter threw living out its life (1 s).
    let sparks = &effect.low[0];
    assert_eq!(effect.shows(&sparks.layers), (0.5, 0.6 + 1.0));
}

#[test]
fn a_beat_naming_what_is_not_there_is_an_error_saying_what_was_meant() {
    for (target, says) in [
        (r#""beats": [ { "lead": ["showr"] } ]"#, "beat `beat 1`: `lead`: no layer or `use` `showr`: did you mean `shower`?"),
        (r#""beats": [ { "name": "hit", "lead": ["shower/sparkz"] } ]"#, "beat `hit`: `lead`: no layer or `use` `shower/sparkz`: did you mean `shower/sparks`?"),
        (r#""beats": [ { "lead": ["own"], "over": ["lat"] } ]"#, "`over`: no layer or `use` `lat`: did you mean `late`?"),
        (r#""beats": [ { "leed": ["own"] } ]"#, "`beats`: no field `leed`: did you mean `lead`?"),
        (r#""beats": [ { "lead": ["own"], "by": "bdy" } ]"#, "`beats`: unknown variant `bdy`"),
        (r#""beats": [ { "lead": [] } ]"#, "its `lead` names nothing"),
        (r#""beats": [ { "lead": ["shower"], "over": ["shower/ring"] } ]"#, "layer `shower/ring` is both in its `lead` and `over` it"),
        (r#""beats": [ { "lead": ["own"], "start": 1, "end": 0.5 } ]"#, "its window (1..0.5) is empty"),
        (r#""beats": [ { "lead": ["own"], "start": 3 } ]"#, "it starts at 3 s, when the effect (2 s) has ended"),
        (r#""low": ["shower/lmap"]"#, "`low`: no layer or `use` `shower/lmap`: did you mean `shower/lamp`?"),
        (r#""reference": 3"#, "`reference` is a path"),
    ] {
        let error = targeted(target).err().unwrap_or_else(|| panic!("{target} was read"));
        assert!(error.starts_with("vfx effect `host`: ") && error.contains(says), "{error}\n  should say: {says}");
    }
}

#[test]
fn a_parts_target_is_its_own_and_an_effect_using_it_does_not_take_it_on() {
    let shower = SHOWER.replace(r#""size": 2,"#, r#""size": 2, "beats": [ { "lead": ["sparks"], "end": 0.2 } ], "low": ["sparks"],"#);
    let library = parse_effects(&[("shower", &shower), ("host", HOST)]).unwrap_or_else(|e| panic!("{e}"));
    let part = library.effect(library.id("shower").unwrap());
    assert_eq!((part.beats.len(), part.low.len()), (1, 1));
    let host = library.effect(library.id("host").unwrap());
    assert!(host.beats.is_empty() && host.low.is_empty() && host.reference.is_none());
}

#[test]
fn a_muted_copy_draws_all_but_the_layers_it_mutes_exactly_as_the_original_does() {
    let mut library = library();
    let id = library.id("fireball").unwrap();
    let embers = library.effect(id).layers.iter().position(|l| l.name == "embers").unwrap();
    let copy = library.muted(id, "fireball without embers", &[embers]);
    assert_ne!(copy, id);
    assert_eq!(library.muted(id, "fireball without embers", &[embers]), copy, "the same name is the same copy");
    let at = |id: EffectId| {
        let mut out = Output::default();
        play(&library, &Instance::at(id, 7, 0.5, [0.0, 1.0, 5.0], [0.0, 0.0, 1.0]), Quality::Max, &mut out);
        out
    };
    let (whole, muted) = (at(id), at(copy));
    assert!(!whole.particles.is_empty() && muted.particles.is_empty(), "its embers are never drawn");
    assert_eq!((whole.sprites, whole.meshes.len(), whole.lights.len()), (muted.sprites, muted.meshes.len(), muted.lights.len()), "the rest as it was");
}

#[test]
fn lint_finds_a_beat_it_cannot_measure_or_that_cannot_win_and_what_low_never_draws() {
    let with = |target: &str| found(&SOUND.replace(r#""size": 1.4,"#, &format!(r#""size": 1.4, {target},"#)));
    let sound = r#""beats": [ { "name": "hit", "lead": ["flash", "fire"], "end": 0.3, "over": ["smoke"] } ], "low": ["fire", "billows"]"#;
    assert_eq!(with(sound), [], "a beat its lead plays in, and what low draws");
    for (target, code) in [
        (r#""beats": [ { "lead": ["light"] } ]"#, "target-lights"),
        (r#""beats": [ { "lead": ["fire"], "over": ["light"] } ]"#, "target-lights"),
        (r#""low": ["light"]"#, "target-lights"),
        (r#""beats": [ { "name": "late", "lead": ["flash"], "start": 0.6, "end": 1 } ]"#, "beat-idle"),
        (r#""low": ["sparks"]"#, "low-dropped"),
        (r#""low": ["cloud"]"#, "low-dropped"),
    ] {
        assert_eq!(with(target), [(code, String::new())], "{target}");
    }
}
