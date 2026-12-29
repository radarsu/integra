//! A thing made from its recipe, read back as a game reads it.

use std::path::{Path, PathBuf};

use integra_craft::recipe::Recipe;
use integra_model::{Files, load, parse_glb};
use serde_json::Value;

/// A box and the lid set a tenth over it, turned and moved into place, shut and open.
const BOX: &str = r#"{
  "name": "box", "size": 64,
  "surfaces": {
    "wood": { "color": "[0.25, 0.12, 0.04]", "roughness": "0.7" },
    "tin": { "color": "[0.5, 0.5, 0.5]", "roughness": "0.3", "metalness": "1" }
  },
  "shapes": [
    { "surface": "wood", "at": "[0, 0.1, 0]", "block": { "size": "[0.4, 0.2, 0.3]" } },
    { "surface": "tin", "material": "lid", "at": "[0, 0.21, 0]", "apart": [0, 3, 0], "block": { "size": "[0.4, 0.02, 0.3]" } }
  ],
  "models": [{
    "file": "data/box.glb", "axes": [[0, 0, -1], [0, 1, 0], [1, 0, 0]], "at": [0, 1, 0],
    "recipes": {
      "box": { "name": "Box", "materials": { "lid": { "roughness": 1, "coat": 0.5 } } },
      "box-open": { "name": "Box, open", "hide": ["lid"] }
    }
  }]
}"#;

/// A pole and a cloth hung from it by a chain of joints, tethered and flown.
const FLAG: &str = r#"{
  "name": "flag", "size": 64,
  "lines": ["turn = 2 * pi * s", "flown = 0", "way(t) = mix(flown, [0, -t, 0], [0, 0, t])", "at(k) = way(k) + [0, 2, 0]"],
  "surfaces": { "cloth": { "color": "[0.5, 0.1, 0.1]", "roughness": "0.9" }, "wood": { "color": "[0.2, 0.1, 0.05]", "roughness": "0.7" } },
  "joints": [
    { "name": "pole" },
    { "name": "cloth.{j + 1}", "times": 1, "at": "at(0)", "parent": "pole" },
    { "name": "cloth.{j + 2}", "times": 2, "at": "at((j + 1) / 2)", "parent": "cloth.{j + 1}" }
  ],
  "shapes": [
    { "surface": "wood", "material": "wood", "at": "[0, 1, 0]", "block": { "size": "[0.05, 2, 0.05]" } },
    {
      "surface": "cloth", "material": "cloth",
      "rides": { "cloth.{j + 1}": "1 - 2 * t", "cloth.{j + 2}": "max(0, 1 - abs(2 * t - 1 - j))" },
      "sheet": { "across": 1, "along": 4, "point": "at(t) + [s, 0, 0]" }
    }
  ],
  "models": [{ "file": "tethered.glb" }, { "file": "flown.glb", "lines": ["flown = 1"], "two_sided": ["cloth"] }]
}"#;

fn made(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("integra-craft-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    std::fs::write(folder.join("box.recipe"), BOX).expect("its recipe");
    let recipe = Recipe::read(&folder.join("box.recipe")).expect("a recipe");
    recipe.write(&recipe.make(&folder, true).expect("a box"), "test", &folder).expect("its files");
    folder
}

#[test]
fn a_thing_stands_otherwise_under_the_same_maps() {
    let folder = std::env::temp_dir().join(format!("integra-craft-flag-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    std::fs::write(folder.join("flag.recipe"), FLAG).expect("its recipe");
    let recipe = Recipe::read(&folder.join("flag.recipe")).expect("a recipe");
    recipe.write(&recipe.make(&folder, true).expect("a flag"), "test", &folder).expect("its files");
    let [tethered, flown] = ["tethered.glb", "flown.glb"].map(|f| parse_glb(&std::fs::read(folder.join(f)).expect("a model")).expect("a GLB"));
    for (glb, end, both) in [(&tethered, [0.0, 1.0, 0.0], false), (&flown, [0.0, 2.0, 1.0], true)] {
        let joints: Vec<_> = glb.joints.iter().map(|j| (j.name.as_str(), j.parent)).collect();
        assert_eq!(joints, [("pole", None), ("cloth.1", Some(0)), ("cloth.2", Some(1)), ("cloth.3", Some(2))]);
        let cloth = glb.primitives.iter().find(|p| glb.materials[p.material].name == "cloth").expect("a cloth");
        let last = cloth.positions.iter().position(|p| (*p - end.into()).length() < 1e-5).expect("the cloth's end");
        assert_eq!((cloth.joints[last][0], cloth.weights[last][0]), (3, 1.0));
        assert!(glb.materials.iter().all(|m| m.double_sided == (both && m.name == "cloth")));
    }
    assert_eq!(tethered.primitives[1].uvs, flown.primitives[1].uvs);
    let other = |lines: &str| Recipe { models: serde_json::from_str(lines).expect("models"), ..recipe.clone() }.make(&folder, true).err().expect("no flag");
    assert!(other(r#"[{"file": "a.glb", "lines": ["blown = 1"]}]"#).contains("`blown` is not one of"));
    std::fs::remove_dir_all(folder).expect("a clean end");
}

/// The game's data as the box left it.
struct Data(PathBuf);

impl Files for Data {
    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.0.join(path)).ok()
    }

    fn read_bytes(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.0.join(path)).ok()
    }
}

fn json(file: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(file).expect("a file")).expect("JSON")
}

#[test]
fn a_thing_is_read_back_as_it_was_told() {
    let folder = made("told");
    let glb = parse_glb(&std::fs::read(folder.join("data/box.glb")).expect("a model")).expect("a GLB");
    let of = |material: &str| {
        let material = glb.materials.iter().position(|m| m.name == material).expect("its material");
        let points = glb.primitives.iter().filter(|p| p.material == material).flat_map(|p| &p.positions);
        points.fold([f32::MAX, f32::MIN, f32::MAX, f32::MIN], |[a, b, c, d], p| [a.min(p.x), b.max(p.x), c.min(p.y), d.max(p.y)])
    };
    // Turned a quarter, moved up, and the lid back on after it was baked away from its box.
    for (have, want) in [(of("box"), [-0.15, 0.15, 1.0, 1.2]), (of("lid"), [-0.15, 0.15, 1.2, 1.22])] {
        assert!(have.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3), "{have:?}, not {want:?}");
    }
    std::fs::remove_dir_all(folder).expect("a clean end");
}

#[test]
fn a_game_draws_it_as_its_recipes_say() {
    let folder = made("drawn");
    let (shut, open) = (json(&folder.join("data/box.json")), json(&folder.join("data/box-open.json")));
    assert_eq!(shut["materials"]["lid"]["color"], "#bcbcbc", "the lid's own colour, so that its coat tints nothing");
    assert!(open.get("materials").is_none() && open.get("hide").is_none());
    assert_eq!(open["meshes"][0]["hide"][0], "lid");
    let files = Data(folder.join("data"));
    let shown = |recipe: &str| {
        let model = load(recipe, &files).unwrap_or_else(|e| panic!("{recipe}: {e:?}"));
        let mesh = &model.meshes[0];
        let drawn = mesh.asset.primitives.iter().filter(|p| !mesh.hidden[p.material]);
        drawn.map(|p| p.indices.len() / 3).sum::<usize>()
    };
    assert_eq!((shown("box.json"), shown("box-open.json")), (24, 12));
    std::fs::remove_dir_all(folder).expect("a clean end");
}

#[test]
fn a_recipe_is_like_another_but_for_what_it_says() {
    let folder = std::env::temp_dir().join(format!("integra-craft-like-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    std::fs::write(folder.join("flag.recipe"), FLAG).expect("a recipe");
    let told = |other: &str| {
        std::fs::write(folder.join("bare.recipe"), format!(r#"{{ "name": "bare", "like": "flag.recipe", "size": 64, {other} }}"#)).expect("its recipe");
        Recipe::read(&folder.join("bare.recipe"))
    };
    let bare = told(r#""without": ["cloth"], "lines": ["flown = 1"], "surfaces": { "wood": { "color": "[0.5, 0, 0]", "roughness": "0.7" } }, "models": [{ "file": "bare.glb" }]"#).expect("a recipe");
    bare.write(&bare.make(&folder, true).expect("a pole"), "test", &folder).expect("its file");
    let glb = parse_glb(&std::fs::read(folder.join("bare.glb")).expect("a model")).expect("a GLB");
    assert_eq!(glb.materials.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["wood"]);
    assert_eq!(glb.joints.len(), 4);
    let flag = Recipe::read(&folder.join("flag.recipe")).expect("a recipe");
    assert_eq!((bare.lines.len(), bare.lines.contains(&"flown = 1".to_string())), (flag.lines.len(), true));
    assert!(format!("{:?}", bare.surfaces["wood"]).contains("0.5"));
    assert!(told(r#""without": ["silk"]"#).is_err_and(|e| e.contains("nothing of `silk`")));
    assert!(told(r#""lines": ["furled = 1"]"#).is_err_and(|e| e.contains("furled")));
    std::fs::remove_dir_all(&folder).expect("cleared");
}
