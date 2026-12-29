//! A bake for another tool: a surface it made (gear fitted to a body, say) as arrays, its materials as
//! [`surface::Recipe`]s, and the maps and coordinates given back.
//!
//! `NAME.json` ([`Job`]) says what `NAME.bin` holds, little-endian and in this order, for the surface and then,
//! if it has one, the detailed surface its maps are taken from:
//! points `f32 × 3`, each carried name's `f32`, triangles `u32 × 3`, surfaces `u32`, then per triangle corner
//! metres along `f32 × 2`, metres in its chart `f32 × 2` and, where `normals`, its facing `f32 × 3`.

use std::path::Path;

use integra_model::math::V3;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::bake::{Settings, bake};
use crate::glb;
use crate::maps::Library;
use crate::recipe::Bake;
use crate::skin::Skin;
use crate::surface::{self, Surface};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub size: u32,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub bake: Bake,
    /// How far out of the light surface the detailed one is looked for, metres.
    #[serde(default)]
    pub cage: Option<f32>,
    /// By number.
    pub surfaces: Vec<surface::Recipe>,
    pub mesh: Arrays,
    #[serde(default)]
    pub high: Option<Arrays>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arrays {
    pub points: usize,
    pub triangles: usize,
    /// Names the points carry a number for.
    pub carried: Vec<String>,
    /// Shaded by the angle its faces turn (degrees), or by the normals given.
    #[serde(default)]
    pub sharp: Option<f32>,
}

struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn words(&mut self, count: usize) -> Result<Vec<[u8; 4]>, String> {
        let (now, rest) = self.0.split_at_checked(count * 4).ok_or("the arrays end before they should")?;
        self.0 = rest;
        Ok(now.as_chunks::<4>().0.to_vec())
    }

    fn floats(&mut self, count: usize) -> Result<Vec<f32>, String> {
        Ok(self.words(count)?.into_iter().map(f32::from_le_bytes).collect())
    }

    fn numbers(&mut self, count: usize) -> Result<Vec<u32>, String> {
        Ok(self.words(count)?.into_iter().map(u32::from_le_bytes).collect())
    }

    fn corners<const N: usize>(&mut self, triangles: usize) -> Result<Vec<[[f32; N]; 3]>, String> {
        let all = self.floats(triangles * 3 * N)?;
        Ok(all.as_chunks::<N>().0.as_chunks::<3>().0.to_vec())
    }

    fn skin(&mut self, of: &Arrays, surfaces: &[surface::Recipe]) -> Result<Skin, String> {
        let points: Vec<V3> = self.floats(of.points * 3)?.as_chunks::<3>().0.iter().map(|p| V3::from(*p)).collect();
        let carried = of.carried.iter().map(|name| Ok((name.clone(), self.floats(of.points)?))).collect::<Result<_, String>>()?;
        let triangles = self.numbers(of.triangles * 3)?.as_chunks::<3>().0.to_vec();
        if let Some(i) = triangles.iter().flatten().find(|i| **i as usize >= of.points) {
            return Err(format!("a triangle names point {i} of {}", of.points));
        }
        let surface = self.numbers(of.triangles)?;
        let (along, flat) = (self.corners::<2>(of.triangles)?, self.corners::<2>(of.triangles)?);
        let mut skin = Skin { points, carried, triangles, surface, along, flat, ..Skin::default() };
        match of.sharp {
            Some(angle) => skin.shade(angle.to_radians(), &surfaces.iter().map(|s| s.round).collect::<Vec<_>>()),
            None => skin.normals = self.corners::<3>(of.triangles)?.into_iter().map(|c| c.map(|n| V3::from(n).normalize())).collect(),
        }
        skin.find_charts();
        Ok(skin)
    }
}

/// Do the job `file` says. Beside it: `NAME-base.jpg`, `NAME-normal.jpg`, `NAME-orm.jpg`, and `NAME.out`: per triangle
/// corner its coordinates on the map (`f32 × 2`, down the second), then its facing (`f32 × 3`).
pub fn run(file: &Path) -> Result<Value, String> {
    let error = |path: &Path, e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let text = std::fs::read_to_string(file).map_err(|e| error(file, &e))?;
    let job: Job = serde_json::from_str(&text).map_err(|e| error(file, &e))?;
    let arrays = file.with_extension("bin");
    let bytes = std::fs::read(&arrays).map_err(|e| error(&arrays, &e))?;
    let mut bytes = Bytes(&bytes);
    let skin = bytes.skin(&job.mesh, &job.surfaces)?;
    let high = job.high.as_ref().map(|h| bytes.skin(h, &job.surfaces)).transpose()?;
    if !bytes.0.is_empty() {
        return Err(format!("{} bytes of arrays are left over", bytes.0.len()));
    }
    let mut library = Library::new(file.parent().unwrap_or(Path::new(".")));
    let names = surface::carried(&high.as_ref().unwrap_or(&skin).carried);
    let surfaces = job
        .surfaces
        .iter()
        .enumerate()
        .map(|(i, s)| Surface::new(s, &mut library, &names).map_err(|e| format!("surface {i}: {e}")))
        .collect::<Result<Vec<_>, _>>()?;
    let mut settings = job.bake.over(Settings::new(job.size));
    settings.cage = job.cage.unwrap_or(settings.cage);
    let settings = if job.draft { settings.draft() } else { settings };
    let baked = bake(&skin, high.as_ref(), &surfaces, &library, settings)?;
    let beside = |end: &str| file.with_file_name(format!("{}{end}", file.file_stem().and_then(|n| n.to_str()).unwrap_or("job")));
    for (what, bytes) in ["base", "normal", "orm"].iter().zip(glb::pictures(&baked.maps)?) {
        let path = beside(&format!("-{what}.jpg"));
        std::fs::write(&path, bytes).map_err(|e| error(&path, &e))?;
    }
    let uv = baked.laid.uv.iter().flatten().flatten().copied();
    let facing = skin.normals.iter().flatten().flat_map(|n| n.to_array());
    let out: Vec<u8> = uv.chain(facing).flat_map(f32::to_le_bytes).collect();
    std::fs::write(beside(".out"), out).map_err(|e| error(file, &e))?;
    Ok(json!({"size": settings.size, "texels": baked.laid.texels, "used": baked.laid.used}))
}
