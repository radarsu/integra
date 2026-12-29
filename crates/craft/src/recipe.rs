//! A thing's recipe, and the making of it.

use std::collections::BTreeMap;
use std::path::Path;

use integra_math::color::{linear_to_srgb8, srgb8_to_linear};
use integra_model::texture::rasterise;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::bake::{Baked, Settings, bake};
use crate::expr::Told;
use crate::glb::{self, Model};
use crate::maps::Library;
use crate::skin::{CARRIED, Skin};
use crate::solid::{RIDING, Shape, Shop, Worn, one};
use crate::surface::{self, Surface};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub name: String,
    /// What it is and what it is after, for its next maker.
    #[serde(default)]
    pub note: String,
    /// Another recipe beside this one it is like: its shapes, joints, lines and surfaces are that one's, but for
    /// what this one says (its own lines and surfaces stand in for those of the same names).
    #[serde(default)]
    pub like: Option<String>,
    /// The materials whose shapes it goes without, of what it is like.
    #[serde(default)]
    pub without: Vec<String>,
    /// Texels a side of its maps.
    pub size: u32,
    #[serde(default)]
    pub bake: Bake,
    /// Edges that turn more than this are sharp, degrees.
    #[serde(default = "sharp")]
    pub sharp: f32,
    /// Lines before every shape's.
    #[serde(default)]
    pub lines: Vec<String>,
    /// Files of surfaces by name, beside this one, that things share.
    #[serde(default)]
    pub stock: Vec<String>,
    /// Its own, before any in stock.
    #[serde(default)]
    pub surfaces: BTreeMap<String, surface::Recipe>,
    #[serde(default)]
    pub shapes: Vec<Shape>,
    /// Parents first; none: one, `root`, at the origin.
    #[serde(default)]
    pub joints: Vec<Joint>,
    /// What is written of it. None: a thing others are made with.
    #[serde(default)]
    pub models: Vec<Written>,
}

/// A joint, or a chain or a grid of them told as one.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Joint {
    /// What stands in braces is an expression over `j`, which of them it is: `tail.{j + 1}`.
    pub name: String,
    #[serde(default = "one")]
    pub times: u32,
    /// Where, over the recipe's lines and `j`; else at the origin.
    #[serde(default)]
    pub at: Option<String>,
    /// The one it hangs from, told as its own name is.
    #[serde(default)]
    pub parent: Option<String>,
}

/// `text` over the recipe's lines for the `j`th of a joint: no shape's `s` or `t` is anywhere but at 0.
fn joined(text: &str, lines: &[String], j: u32) -> Result<[f32; 3], String> {
    Ok(Told::new(&RIDING, lines, text)?.at(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, j as f32]))
}

/// `told` with every expression in braces worked out, to the nearest whole number.
fn spelled(told: &str, lines: &[String], j: u32) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = told;
    while let Some((before, after)) = rest.split_once('{') {
        let (of, more) = after.split_once('}').ok_or_else(|| format!("`{told}`: `}}` is missing"))?;
        out += before;
        out += &joined(of, lines, j)?[0].round().to_string();
        rest = more;
    }
    Ok(out + rest)
}

/// Every joint `told`, and which each telling comes to by the name it is told by.
fn skeleton(told: &[Joint], lines: &[String]) -> Result<(Vec<glb::Joint>, BTreeMap<String, Vec<u16>>), String> {
    let (mut all, mut of) = (Vec::new(), BTreeMap::new());
    for joint in told {
        let mut numbers = Vec::new();
        for j in 0..joint.times {
            numbers.push(all.len() as u16);
            all.push(glb::Joint {
                name: spelled(&joint.name, lines, j)?,
                at: joint.at.as_ref().map_or(Ok([0.0; 3]), |at| joined(at, lines, j))?,
                parent: joint.parent.as_ref().map(|p| spelled(p, lines, j)).transpose()?,
            });
        }
        if of.insert(joint.name.clone(), numbers).is_some() {
            return Err(format!("two joints are told as `{}`", joint.name));
        }
    }
    Ok((all, of))
}

fn sharp() -> f32 {
    50.0
}

/// What a recipe says of its bake ([`Settings`]), else the usual.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bake {
    pub occlusion: Option<f32>,
    pub reach: Option<f32>,
    pub round: Option<f32>,
    pub near: Option<f32>,
}

impl Bake {
    pub fn over(&self, usual: Settings) -> Settings {
        Settings {
            occlusion: self.occlusion.unwrap_or(usual.occlusion),
            reach: self.reach.unwrap_or(usual.reach),
            round: self.round.unwrap_or(usual.round),
            near: self.near.unwrap_or(usual.near),
            ..usual
        }
    }
}

/// A model written of a thing.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Written {
    /// Its `.glb`, from the game's folder.
    pub file: String,
    /// The game's own recipes of it by name, each written beside it as `NAME.json`: `meshes` is filled
    /// in, with the materials the recipe has it `hide`.
    #[serde(default)]
    pub recipes: BTreeMap<String, Value>,
    /// Lines in the place of the recipe's of the same names: the thing standing otherwise (a kite tethered and flown,
    /// a gate shut and open), under the same maps.
    #[serde(default)]
    pub lines: Vec<String>,
    /// Placed otherwise, on joints of its own: worn on a back what hangs on a wall. Where its x, y and z go.
    #[serde(default)]
    pub axes: Option<[[f32; 3]; 3]>,
    #[serde(default)]
    pub at: [f32; 3],
    #[serde(default)]
    pub joints: Vec<Joint>,
    /// The materials drawn from both sides: a ribbon, and what is worn over clothes (a game takes a mesh of one
    /// side for a body).
    #[serde(default)]
    pub two_sided: Vec<String>,
}

/// A thing made: its form as each of its models has it, its maps, and the numbers a maker looks at.
pub struct Made {
    pub forms: Vec<Skin>,
    pub baked: Baked,
    pub pictures: [Vec<u8>; 3],
    materials: Vec<String>,
    of: Vec<usize>,
    /// What each material comes to over all its texels, as a game's recipe names a colour.
    tones: Vec<String>,
}

fn read<T: for<'a> Deserialize<'a>>(file: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))
}

/// Every surface the shapes of a recipe and of the things it is made with are covered in, each once to a material.
type Surfaces = Vec<(Worn, surface::Recipe)>;

/// A recipe's shapes, their surfaces' numbers among `surfaces` (new ones added).
fn form(recipe: &Recipe, folder: &Path, surfaces: &mut Surfaces) -> Result<Skin, String> {
    let mut known = BTreeMap::new();
    for file in &recipe.stock {
        known.extend(read::<BTreeMap<String, surface::Recipe>>(&folder.join(file))?);
    }
    known.extend(recipe.surfaces.clone());
    let mut numbers = BTreeMap::new();
    for shape in recipe.shapes.iter().filter(|s| s.thing.is_none()) {
        let Some(surface) = known.get(&shape.surface) else {
            return Err(format!("{}: nothing says what `{}` is", recipe.name, shape.surface));
        };
        let worn = shape.worn();
        let same = |(known, of): &(Worn, surface::Recipe)| *known == worn && of == surface;
        let at = surfaces.iter().position(same).unwrap_or_else(|| {
            surfaces.push((worn.clone(), surface.clone()));
            surfaces.len() - 1
        });
        numbers.insert(worn, at as u32);
    }
    let mut things = BTreeMap::new();
    for file in recipe.shapes.iter().filter_map(|s| s.thing.as_ref()) {
        if !things.contains_key(file) {
            let path = folder.join(file);
            things.insert(file.clone(), form(&Recipe::read(&path)?, path.parent().unwrap_or(folder), surfaces)?);
        }
    }
    let (_, joints) = skeleton(&recipe.joints, &recipe.lines)?;
    let shop = Shop { lines: &recipe.lines, surfaces: &numbers, joints: &joints, things: &things };
    let mut skin = Skin::default();
    for (which, shape) in recipe.shapes.iter().enumerate() {
        shape.lay(&shop, which as u32, &mut skin).map_err(|e| format!("{}, shape {which} ({}): {e}", recipe.name, shape.surface))?;
    }
    if !skin.rides.is_empty() {
        skin.rides.resize(skin.points.len(), vec![(0, 1.0)]);
    }
    Ok(skin)
}

/// Each material's texels' average, in linear light: `#rrggbb`.
fn tones(skin: &Skin, baked: &Baked, of: &[usize], materials: usize) -> Vec<String> {
    let (wide, high) = (baked.maps.width, baked.maps.height);
    let mut sums = vec![[0.0f64; 4]; materials];
    for (uv, surface) in baked.laid.uv.iter().zip(&skin.surface) {
        let sum = &mut sums[of[*surface as usize]];
        rasterise(*uv, wide, high, 0.0, |x, y| {
            let at = ((y * wide + x) * 4) as usize;
            (0..3).for_each(|k| sum[k] += f64::from(srgb8_to_linear(baked.maps.base_color[at + k])));
            sum[3] += 1.0;
        });
    }
    let hex = |sum: &[f64; 4]| (0..3).map(|k| format!("{:02x}", linear_to_srgb8((sum[k] / sum[3].max(1.0)) as f32))).collect::<String>();
    sums.iter().map(|sum| format!("#{}", hex(sum))).collect()
}

/// `lines` with those of `otherwise` in the place of the ones they are named as.
fn standing(lines: &[String], otherwise: &[String], of: &str) -> Result<Vec<String>, String> {
    fn named(line: &str) -> &str {
        line.split(['=', '(']).next().unwrap_or(line).trim()
    }
    let mut lines = lines.to_vec();
    for line in otherwise {
        let mut same = lines.iter_mut().filter(|l| named(l) == named(line));
        let (Some(its), None) = (same.next(), same.next()) else {
            return Err(format!("{of}: `{}` is not one of the recipe's lines, to stand otherwise", named(line)));
        };
        its.clone_from(line);
    }
    Ok(lines)
}

impl Recipe {
    pub fn read(file: &Path) -> Result<Recipe, String> {
        let told: Recipe = read(file)?;
        let Some(like) = &told.like else { return Ok(told) };
        let base = Recipe::read(&file.with_file_name(like))?;
        told.over(base)
    }

    /// What it says, over `base`, which it is like.
    fn over(self, base: Recipe) -> Result<Recipe, String> {
        let left = |s: &Shape| s.material.as_ref().is_none_or(|m| !self.without.contains(m));
        if let Some(none) = self.without.iter().find(|m| !base.shapes.iter().any(|s| s.material.as_ref() == Some(*m))) {
            return Err(format!("{}: `{}` has nothing of `{none}` to go without", self.name, base.name));
        }
        let mut surfaces = base.surfaces;
        surfaces.extend(self.surfaces);
        Ok(Recipe {
            lines: standing(&base.lines, &self.lines, &self.name)?,
            stock: [base.stock, self.stock].concat(),
            surfaces,
            shapes: base.shapes.into_iter().filter(left).chain(self.shapes).collect(),
            joints: if self.joints.is_empty() { base.joints } else { self.joints },
            ..self
        })
    }

    /// Its form as `model` has it: `skin`, or its points where the model's own lines put them.
    fn stands(&self, model: &Written, beside: &Path, skin: &Skin, round: &[bool]) -> Result<Skin, String> {
        let mut out = skin.clone();
        if !model.lines.is_empty() {
            let other = form(&Recipe { lines: standing(&self.lines, &model.lines, &model.file)?, ..self.clone() }, beside, &mut Surfaces::new())?;
            if other.points.len() != skin.points.len() {
                return Err(format!("{}: its lines make another thing of it, not the same standing otherwise", model.file));
            }
            out.points = other.points;
            out.shade(self.sharp.to_radians(), round);
        }
        // What was taken apart to be baked goes back.
        out.points.iter_mut().zip(std::mem::take(&mut out.apart)).for_each(|(p, apart)| *p = *p - apart);
        Ok(out)
    }

    /// Make it: `beside` is the folder its files and maps are named from.
    pub fn make(&self, beside: &Path, draft: bool) -> Result<Made, String> {
        let mut surfaces = Surfaces::new();
        let mut skin = form(self, beside, &mut surfaces)?;
        let round: Vec<bool> = surfaces.iter().map(|(_, s)| s.round).collect();
        skin.shade(self.sharp.to_radians(), &round);
        skin.without_slivers();
        let forms = self.models.iter().map(|m| self.stands(m, beside, &skin, &round)).collect::<Result<_, _>>()?;
        let mut library = Library::new(beside);
        let made = surfaces
            .iter()
            .map(|((name, _), recipe)| Surface::new(recipe, &mut library, &CARRIED).map_err(|e| format!("{}, surface `{name}`: {e}", self.name)))
            .collect::<Result<Vec<_>, _>>()?;
        let settings = self.bake.over(Settings::new(self.size));
        let settings = if draft { settings.draft() } else { settings };
        let baked = bake(&skin, None, &made, &library, settings)?;
        let pictures = glb::pictures(&baked.maps)?;
        let mut materials: Vec<String> = Vec::new();
        let of = surfaces
            .iter()
            .map(|((_, material), _)| {
                let name = material.as_ref().unwrap_or(&self.name);
                materials.iter().position(|m| m == name).unwrap_or_else(|| {
                    materials.push(name.clone());
                    materials.len() - 1
                })
            })
            .collect::<Vec<usize>>();
        let tones = tones(&skin, &baked, &of, materials.len());
        Ok(Made { forms, baked, pictures, materials, of, tones })
    }

    /// Its models' files under `root`, written; what each holds.
    pub fn write(&self, made: &Made, generator: &str, root: &Path) -> Result<Vec<Value>, String> {
        let save = |path: &Path, bytes: &[u8]| {
            let folder = path.parent().unwrap_or(root);
            std::fs::create_dir_all(folder).and_then(|()| std::fs::write(path, bytes)).map_err(|e| format!("{}: {e}", path.display()))
        };
        let mut out = Vec::new();
        for (model, form) in self.models.iter().zip(&made.forms) {
            let mut skin = form.clone();
            if model.axes.is_some() || model.at != [0.0; 3] {
                let axes = model.axes.unwrap_or([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]).map(|a| integra_model::math::V3::from(a).normalize());
                if axes[0].cross(axes[1]).dot(axes[2]) < 0.999 {
                    return Err(format!("{}: its axes are not square to one another, or left-handed", model.file));
                }
                let turned = |v: integra_model::math::V3| axes[0] * v.x + axes[1] * v.y + axes[2] * v.z;
                skin.points.iter_mut().for_each(|p| *p = turned(*p) + model.at.into());
                skin.normals.iter_mut().flatten().for_each(|n| *n = turned(*n));
            }
            let path = root.join(&model.file);
            let name = path.file_stem().and_then(|n| n.to_str()).ok_or_else(|| format!("`{}` names no file", model.file))?;
            let (joints, _) = skeleton(if model.joints.is_empty() { &self.joints } else { &model.joints }, &standing(&self.lines, &model.lines, &model.file)?)?;
            let written = Model { name, generator, joints: &joints, materials: &made.materials, of: &made.of, two_sided: &model.two_sided };
            let bytes = glb::write(&written, &skin, &made.baked, &made.pictures)?;
            save(&path, &bytes)?;
            for (named, recipe) in &model.recipes {
                let mut recipe = recipe.clone();
                let mut mesh = json!({"name": named, "file": format!("{name}.glb"), "cull": false});
                if let Some(hide) = recipe.as_object_mut().and_then(|r| r.remove("hide")) {
                    mesh["hide"] = hide;
                }
                recipe["meshes"] = json!([mesh]);
                // A colour tints the material until it averages to it: its own leaves it as it was baked.
                for (material, tone) in made.materials.iter().zip(&made.tones) {
                    if let Some(of) = recipe.get_mut("materials").and_then(|all| all.get_mut(material)).and_then(Value::as_object_mut) {
                        of.entry("color").or_insert_with(|| json!(tone));
                    }
                }
                let text = serde_json::to_string_pretty(&recipe).map_err(|e| e.to_string())? + "\n";
                save(&path.with_file_name(format!("{named}.json")), text.as_bytes())?;
            }
            let (lo, hi) = skin.size();
            out.push(json!({
                "file": model.file, "bytes": bytes.len(), "triangles": skin.triangles.len(),
                "from": lo.to_array(), "to": hi.to_array(),
            }));
        }
        Ok(out)
    }
}
