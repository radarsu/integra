//! A library's files as they are on disk (`ramps.json`, `textures/*.json`, `effects/*.json`,
//! `debris/*.json`),
//! the effects a command names read out of them (with every effect of the library beside them:
//! one may `use` another), and `integra vfx check`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use integra_vfx::{EffectId, Layers, Library, Sources};
use serde_json::{Value, json};

use super::{finite, round};

pub struct Files {
    pub dir: PathBuf,
    textures: Vec<(String, Vec<u8>)>,
    ramps: Vec<u8>,
    effects: Vec<(String, Vec<u8>)>,
    debris: Vec<(String, Vec<u8>)>,
}

impl Files {
    pub fn read(dir: &Path) -> Result<Files, String> {
        let ramps_path = dir.join("ramps.json");
        let ramps = std::fs::read(&ramps_path).map_err(|e| format!("{}: {e}", ramps_path.display()))?;
        Ok(Files {
            dir: dir.to_path_buf(),
            textures: json_files(&dir.join("textures"))?,
            ramps,
            effects: json_files(&dir.join("effects"))?,
            debris: json_files(&dir.join("debris"))?,
        })
    }

    fn sources(&self) -> Sources<'_> {
        Sources {
            textures: self.textures.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect(),
            ramps: &self.ramps,
            effects: self.effects.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect(),
            debris: self.debris.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect(),
        }
    }

    /// Where the effect `spec` names is: an effect file's path as it is, else
    /// `effects/<name>.json` of the library.
    pub fn path(&self, spec: &str) -> PathBuf {
        if spec.ends_with(".json") { PathBuf::from(spec) } else { self.dir.join("effects").join(format!("{spec}.json")) }
    }

    /// The effect `spec` names, its name and its file: `effects/<name>.json` of the library, or
    /// an effect file's path (read in the library's place, or beside it).
    pub fn effect(&self, spec: &str) -> Result<(String, Vec<u8>), String> {
        if spec.ends_with(".json") {
            let path = PathBuf::from(spec);
            let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("an effect file's name")?.to_string();
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            return Ok((stem, bytes));
        }
        let bytes = self.effects.iter().find(|(n, _)| n == spec).map(|(_, b)| b.clone());
        Ok((spec.to_string(), bytes.ok_or_else(|| format!("no effect `{spec}` in {}", self.dir.join("effects").display()))?))
    }

    /// The library read whole, with `instead` (name, file) in the place of its own effects of
    /// those names, or beside them: everything that could be read, and everything wrong.
    pub fn parse(&self, instead: &[(String, Vec<u8>)]) -> (Library, Vec<String>) {
        let mut sources = self.sources();
        sources.effects.retain(|(name, _)| !instead.iter().any(|(n, _)| n == name));
        sources.effects.extend(instead.iter().map(|(n, b)| (n.as_str(), b.as_slice())));
        Library::parse_all(&sources)
    }

    /// The effect files as they are written, each by name, with `instead` as [`Files::parse`]
    /// puts them (one that is not JSON is left out: `parse` says so).
    pub fn values(&self, instead: &[(String, Vec<u8>)]) -> BTreeMap<String, Value> {
        let own = self.effects.iter().filter(|(name, _)| !instead.iter().any(|(n, _)| n == name));
        own.chain(instead).filter_map(|(name, bytes)| Some((name.clone(), serde_json::from_slice(bytes).ok()?))).collect()
    }

    /// The library with `effects` (name, file) in it ([`Files::parse`]), and where each of them
    /// is in it. Only they (and the effects they use) need parse: another's error is `check`'s to
    /// list.
    pub fn named(&self, effects: &[(String, Vec<u8>)]) -> Result<(Library, Vec<EffectId>), String> {
        let (library, errors) = self.parse(effects);
        let ids = effects.iter().map(|(name, _)| library.id(name).ok_or_else(|| wrong(name, &errors))).collect::<Result<_, _>>()?;
        Ok((library, ids))
    }

    /// [`Files::named`], with the textures' layers decoded: what a renderer draws them from.
    pub fn open(&self, effects: &[(String, Vec<u8>)]) -> Result<(Library, Layers), String> {
        let (library, _) = self.named(effects)?;
        let layers = self.layers(&library)?;
        Ok((library, layers))
    }

    /// Every texture's layer files of `library`, decoded, and their BC7 files beside them when every
    /// one is there: a renderer that decodes BC7 draws from those, as the game's client does
    /// (`INTEGRA_VFX_TEXTURES=png`: the PNGs alone, to compare).
    pub fn layers(&self, library: &Library) -> Result<Layers, String> {
        let read = |file: &str| std::fs::read(self.dir.join("textures").join(file)).ok();
        let layers = Layers::decode(library, read)?;
        let all = library.layer_files().iter().all(|f| self.dir.join("textures").join(integra_vfx::bc7_file(f)).is_file());
        if all && std::env::var("INTEGRA_VFX_TEXTURES").as_deref() != Ok("png") {
            return layers.with_bc7(library, read);
        }
        Ok(layers)
    }

    /// The effects a command names (`specs`: names or files' paths; none: every effect of the
    /// library that reads), in a library of everything that could be read, with what could not.
    /// One named that does not read is the error.
    pub fn chosen(&self, specs: &[String]) -> Result<(Library, Vec<EffectId>, Vec<String>), String> {
        let named: Vec<(String, Vec<u8>)> = specs.iter().map(|spec| self.effect(spec)).collect::<Result<_, _>>()?;
        let (library, errors) = self.parse(&named);
        let ids = if named.is_empty() {
            library.effects().map(|(id, _)| id).collect()
        } else {
            named.iter().map(|(name, _)| library.id(name).ok_or_else(|| wrong(name, &errors))).collect::<Result<_, _>>()?
        };
        Ok((library, ids, errors))
    }
}

/// Why effect `name` is not in a library read with `errors`: its own error, or the first of what
/// it stands on (a texture, the ramps).
fn wrong(name: &str, errors: &[String]) -> String {
    let own = format!("vfx effect `{name}`");
    let base = errors.iter().find(|e| !e.starts_with("vfx effect"));
    errors.iter().find(|e| e.starts_with(&own)).or(base).cloned().unwrap_or(own)
}

/// Every `.json` file in `dir` by stem, in name order (none if `dir` is not there).
fn json_files(dir: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(Vec::new()) };
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_some_and(|e| e == "json") {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
            files.push((stem, std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?));
        }
    }
    files.sort();
    Ok(files)
}

/// What `check` says of one effect: what it is, and its static findings (`integra vfx lint`).
fn checked(library: &Library, id: EffectId) -> Value {
    let effect = library.effect(id);
    json!({
        "name": effect.name,
        "part": effect.part,
        "duration": finite(effect.duration),
        "size": round(effect.size as f64, 3),
        "layers": effect.layers.len(),
        "uses": effect.uses,
        "findings": integra_vfx::lint(library, id),
    })
}

pub fn check(dir: &Path) -> Result<Value, String> {
    let start = Instant::now();
    let files = Files::read(dir)?;
    // Every effect together (one may use another), everything wrong listed.
    let (library, mut errors) = files.parse(&[]);
    let mut layers = 0;
    match files.layers(&library) {
        Ok(decoded) => layers = decoded.texels.len(),
        Err(e) => errors.push(e),
    }
    let effects: Vec<Value> = library.effects().map(|(id, _)| checked(&library, id)).collect();
    let found = |severity: &str| effects.iter().flat_map(|e| e["findings"].as_array()).flatten().filter(|f| f["severity"] == severity).count();
    Ok(json!({
        "ok": errors.is_empty(),
        "library": dir.display().to_string(),
        "textures": files.textures.len(),
        "layers": layers,
        "ramps": library.ramps.iter().map(|r| r.0.clone()).collect::<Vec<_>>(),
        "effects": effects,
        "errors": errors,
        "warn": found("warn"),
        "note": found("note"),
        "ms": round(start.elapsed().as_secs_f64() * 1000.0, 1),
    }))
}

/// A small library in memory for the tests of what needs no renderer: one mask texture
/// (`noise`, channels `fbm` and `fine`), one flipbook (`puff_book`), two ramps (`fire`,
/// `white`), and `effects` (name, file).
#[cfg(test)]
pub fn fixture(effects: &[(&str, &str)]) -> Library {
    let noise = br#"{ "kind": "mask", "tile": true, "channels": ["fbm", "fine"], "layers": ["noise.png"] }"#;
    let book = br#"{ "kind": "flipbook", "about": "A puff of smoke, looping.", "cols": 4, "rows": 2, "frames": 8, "fps": 24, "loop": true, "layers": ["puff.a.png", "puff.b.png"] }"#;
    let (library, errors) = Library::parse_all(&Sources {
        textures: vec![("noise", noise.as_slice()), ("puff_book", book.as_slice())],
        ramps: br##"{ "fire": { "about": "A wood fire: orange to a white-hot top.", "stops": [[0, [0, 0, 0]], [0.5, "#ff6a00"], [1, [6, 5, 3]]] },
            "white": [[0, [0, 0, 0]], [1, [1, 1, 1]]] }"##,
        effects: effects.iter().map(|(name, text)| (*name, text.as_bytes())).collect(),
        ..Default::default()
    });
    assert!(errors.is_empty(), "{errors:?}");
    library
}

/// A game for those tests: no library on disk, and presets by the qualities' own names, `low`
/// and `medium` drawing no volumes and no fog as the game's do.
#[cfg(test)]
pub fn fixture_game() -> super::Game {
    super::Game {
        library: PathBuf::new(),
        preset: Box::new(|name| {
            let quality = integra_vfx::Quality::named(name)?;
            let mut settings = integra_render::Settings::default();
            if quality < integra_vfx::Quality::High {
                settings.vfx_volumes = integra_render::VolumeDetail::Off;
                settings.volumetrics = integra_render::Volumetrics::Off;
            }
            Ok((settings, quality))
        }),
        figure: None,
        sizes: Box::new(std::collections::BTreeMap::new),
        things: Box::new(Vec::new),
    }
}
