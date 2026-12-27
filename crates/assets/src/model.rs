//! `model pack`: bake recipes offline into model assets (`integra_model::asset`) for a
//! target that should not bake at start-up (the browser), with a manifest naming them. A model
//! with surface maps is written once per texture tier ([`TIERS`]: its maps at most that size,
//! `integra_model::tiers`, each distinct size once) and format (RGBA8 maps, whose mip chains the
//! renderer makes; BC7 and ASTC 4×4 with their chains: `blocks`), so a client downloads and holds
//! only the one its device can afford.
//!
//! ```text
//! <out>/manifest.json   {"version": n, "models": {"<recipe>": {"source": "...", "variants": [
//!                         {"tier": n, "size": longest side (at most the tier),
//!                          "format": "rgba8" | "bc7" | "astc" | "none",
//!                          "file": "...", "bytes": n, "gpu": bytes its maps take on the GPU}]}}}
//! <out>/<name>.<content hash>.imodel
//! ```
//!
//! With `--as-written` a recipe is baked as its own files say, no budget applied, and its tiers are
//! written as RGBA8 alone: the very model a client baking it at run time would make, for a client that
//! would otherwise bake it. RGBA8 is by far the smallest to download of small maps (as JPEG and PNG);
//! a client whose GPU takes BC7 compresses it as it arrives (`integra_model::encode`).
//!
//! A `.glb` among the recipes is a scan (`integra_model::scan`): packed as it is, its levels of
//! detail kept apart, its maps at the same tiers.
//!
//! Recipes are keyed by their path relative to `--root` (as the game names them). A recipe whose
//! source hash (its files, the budget and the asset format) matches the manifest is not baked
//! again, so running this on every build costs only reading the recipes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use integra_math::hash::Fnv64;
use integra_model::asset::{self, Budget, Hashing};
use integra_model::tiers::{self, BlockFormat};
use serde_json::{Value, json};

/// The longest sides surface maps are packed at, texels. A character look's smallest is the tail
/// a client holds for as long as it holds the look, its finer ones fetched as the screen needs
/// them (`crates/web/src/loading/sharpness.rs`); another model is fetched at one, by the graphics
/// preset and the device's memory (`crates/web/src/loading.rs`'s `look_tier`). A recipe packed at
/// other tiers is packed again (they are mixed into its source hash).
pub const TIERS: [u32; 4] = [512, 1024, 2048, 4096];

struct Disk;

impl integra_model::Files for Disk {
    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn read_bytes(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }
}

/// Bake recipes offline into model assets (mesh, skeleton, materials, compressed textures;
/// versioned and content-hashed) plus a manifest.json, for clients that load rather than bake.
/// Recipes already packed from the same files and budget are skipped.
#[derive(clap::Args)]
pub struct Pack {
    #[arg(required = true)]
    pub recipes: Vec<PathBuf>,
    /// Recipes are named by their path relative to this directory.
    #[arg(long)]
    pub root: PathBuf,
    /// Where the assets and manifest.json go.
    #[arg(long)]
    pub out: PathBuf,
    /// Coarsest voxel size to bake at (metres).
    #[arg(long, default_value_t = 0.011)]
    pub resolution: f32,
    /// Longest side of imported meshes' textures.
    #[arg(long, default_value_t = 1024)]
    pub texture_size: u32,
    /// Smallest detail texel (metres).
    #[arg(long, default_value_t = 0.002)]
    pub texel: f32,
    /// Bake every recipe as its files say (no budget: `--resolution`, `--texture-size` and
    /// `--texel` are not applied) and write its tiers in RGBA8 alone, the smallest to download.
    #[arg(long)]
    pub as_written: bool,
    /// Bake even what is up to date.
    #[arg(long)]
    pub force: bool,
}

pub fn pack(job: Pack) -> Result<Value, String> {
    let budget = Budget { resolution: job.resolution, texture_size: job.texture_size, texel: job.texel };
    // What a recipe's source hash mixes in besides its files: the budget, or that none applies.
    let settings = |h: u64| {
        let mut h = Fnv64::resume(if job.as_written { h } else { budget.hash(h) });
        h.write(if job.as_written { b"as written" } else { b"" });
        TIERS.iter().for_each(|tier| h.write(&tier.to_le_bytes()));
        h.finish()
    };
    let manifest_path = job.out.join("manifest.json");
    let mut manifest: BTreeMap<String, Value> = std::fs::read_to_string(&manifest_path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(|m| m["version"] == asset::VERSION)
        .and_then(|m| serde_json::from_value(m["models"].clone()).ok())
        .unwrap_or_default();
    std::fs::create_dir_all(&job.out).map_err(|e| format!("{}: {e}", job.out.display()))?;
    let root = std::path::absolute(&job.root).map_err(|e| e.to_string())?;
    let mut reports = Vec::new();
    for recipe in &job.recipes {
        let absolute = std::path::absolute(recipe).map_err(|e| format!("{}: {e}", recipe.display()))?;
        let key = absolute
            .strip_prefix(&root)
            .map_err(|_| format!("{} is not under --root {}", recipe.display(), root.display()))?
            .to_string_lossy()
            .replace('\\', "/");
        let path = absolute.to_string_lossy().replace('\\', "/");
        let start = Instant::now();
        // A scan (`integra_model::scan`) is its GLB; a recipe is every file it reads, read once
        // here for its source hash.
        let scan = key.ends_with(".glb");
        let (recipe, source) = if scan {
            let bytes = std::fs::read(&path).map_err(|e| format!("{key}: {e}"))?;
            let mut hash = Fnv64::new();
            hash.write(b"scan");
            hash.write(&bytes);
            (Err(bytes), format!("{:016x}", settings(hash.finish())))
        } else {
            let files = Hashing::new(&Disk);
            let model = integra_model::load(&path, &files).map_err(|e| e.to_string())?;
            (Ok(model), format!("{:016x}", settings(files.hash())))
        };
        let existing = manifest.get(&key).cloned();
        let files_of = |entry: &Value| -> Vec<String> {
            entry["variants"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v["file"].as_str().map(str::to_owned))
                .collect()
        };
        if !job.force
            && let Some(entry) = &existing
            && entry["source"] == source
            && !files_of(entry).is_empty()
            && files_of(entry).iter().all(|f| job.out.join(f).is_file())
        {
            reports.push(json!({ "recipe": key, "variants": entry["variants"], "baked": false }));
            continue;
        }
        let baked = match recipe {
            Ok(mut model) => {
                if !job.as_written {
                    budget.apply(&mut model);
                }
                integra_model::bake(&model).map_err(|e| format!("{key}: {e}"))?
            }
            // A scan as it is, its maps no larger than the budget's texture size.
            Err(bytes) => {
                let mut baked = integra_model::scan::bake(&key, &bytes).map_err(|e| format!("{key}: {e}"))?;
                if !job.as_written {
                    baked.textures = baked.textures.map(|t| tiers::at_most(&t, budget.texture_size));
                }
                baked
            }
        };
        let bake_ms = start.elapsed().as_secs_f64() * 1000.0;
        let source_hash = u64::from_str_radix(&source, 16).unwrap();
        let stem = Path::new(&key).file_stem().map_or("model".into(), |s| s.to_string_lossy().into_owned());
        let write = |baked: &integra_model::Baked, blocks: Option<&tiers::Blocks>| -> Result<(String, usize), String> {
            let bytes = asset::write(baked, source_hash, blocks)?;
            let content = asset::header(&bytes)?.content;
            let file = format!("{stem}.{content:016x}.{}", asset::EXTENSION);
            std::fs::write(job.out.join(&file), &bytes).map_err(|e| format!("{file}: {e}"))?;
            Ok((file, bytes.len()))
        };
        let encode_start = Instant::now();
        let mut variants = Vec::new();
        // What the finest tier's maps lose to each block format.
        let mut lost = serde_json::Map::new();
        match &baked.textures {
            None => {
                let (file, bytes) = write(&baked, None)?;
                variants.push(json!({ "size": 0, "format": "none", "file": file, "bytes": bytes, "gpu": 0 }));
            }
            Some(full) => {
                let mut sizes = Vec::new();
                let formats: &[BlockFormat] = if job.as_written { &[] } else { &BlockFormat::ALL };
                for tier in TIERS {
                    let maps = tiers::at_most(full, tier);
                    let size = maps.width.max(maps.height);
                    if sizes.contains(&size) {
                        continue;
                    }
                    sizes.push(size);
                    let mut at_tier = baked.clone();
                    at_tier.textures = Some(maps.clone());
                    let (file, bytes) = write(&at_tier, None)?;
                    let gpu = tiers::rgba8_bytes(maps.width, maps.height);
                    variants.push(
                        json!({ "tier": tier, "size": size, "format": "rgba8", "file": file, "bytes": bytes, "gpu": gpu }),
                    );
                    for &format in formats {
                        let blocks = crate::blocks::compress(&maps, format).map_err(|e| format!("{key}: {e}"))?;
                        lost.insert(format.name().into(), crate::blocks::lost(&maps, &blocks)?.report());
                        let (file, bytes) = write(&at_tier, Some(&blocks))?;
                        variants.push(json!({
                            "tier": tier, "size": size, "format": format.name(), "file": file, "bytes": bytes,
                            "gpu": blocks.bytes(),
                        }));
                    }
                }
            }
        }
        let kept: Vec<String> = variants.iter().filter_map(|v| v["file"].as_str().map(str::to_owned)).collect();
        for old in existing.as_ref().map(files_of).unwrap_or_default() {
            if !kept.contains(&old) {
                let _ = std::fs::remove_file(job.out.join(old));
            }
        }
        manifest.insert(key.clone(), json!({ "source": source, "variants": variants }));
        reports.push(json!({
            "recipe": key,
            "variants": variants,
            "baked": true,
            "bake_ms": bake_ms.round(),
            "encode_ms": (encode_start.elapsed().as_secs_f64() * 1000.0).round(),
            "triangles": baked.report.triangles,
            "textures": baked.textures.as_ref().map(|t| [t.width, t.height]),
            "lost": lost,
            "texel": baked.report.texel,
            "warnings": baked.report.warnings,
        }));
    }
    let text = serde_json::to_string_pretty(&json!({ "version": asset::VERSION, "models": manifest }))
        .map_err(|e| e.to_string())?;
    std::fs::write(&manifest_path, text + "\n").map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    Ok(json!({ "manifest": manifest_path.display().to_string(), "models": reports }))
}
