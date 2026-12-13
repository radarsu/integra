//! Scans: photogrammetry meshes (rocks, logs, stumps) with maps of their own, as models.
//!
//! A scan is a glTF binary of one primitive per level of detail, finest first, each with its own
//! material named `lod0`, `lod1`, …, every material sampling the same three images: base colour
//! (sRGB), tangent-space normal and occlusion-roughness-metalness (glTF's packing: R, G, B). Its
//! texture coordinates stay within 0..1. (A pipeline that makes such files from CC0 sources:
//! the game's `scripts/assets/scans.py`.)
//!
//! [`bake`] makes it a [`Baked`] model as it is, with nothing re-meshed or re-atlased: every
//! level's vertices and triangles one after another (each vertex's material index its level),
//! one root bone, the images decoded as its [`Textures`]. So a scan is packed, stored, fetched and
//! made ready as any model is (`asset`, `tiers`: its maps at each texture tier, block-compressed),
//! and a client draws its levels apart ([`levels`]).

use std::ops::Range;

use crate::bake::{Baked, NO_DECAL, Report, TEXTURED, Textures, Vertex};
use crate::decal::Atlas;
use crate::gltf::{Image, parse_glb};
use crate::math::V3;
use crate::recipe::{Bone, Material, Skeleton};

/// How far texture coordinates may stray outside 0..1 (rounding in the source): they are kept to
/// it, as a packed asset stores them.
const UV_SLACK: f32 = 1e-3;

/// A scan GLB (see the module docs) as a model named `name`.
pub fn bake(name: &str, bytes: &[u8]) -> Result<Baked, String> {
    let asset = parse_glb(bytes)?;
    let mut levels: Vec<(usize, usize)> = Vec::new();
    for (p, primitive) in asset.primitives.iter().enumerate() {
        let material = &asset.materials[primitive.material];
        let level = material
            .name
            .strip_prefix("lod")
            .and_then(|k| k.parse::<usize>().ok())
            .ok_or_else(|| format!("material `{}`: not a level of detail (`lod<k>`)", material.name))?;
        levels.push((level, p));
    }
    levels.sort_unstable();
    if levels.is_empty() || levels.iter().enumerate().any(|(k, (level, _))| *level != k) {
        return Err(format!("levels {:?}: expected lod0, lod1, … one primitive each", levels.iter().map(|l| l.0).collect::<Vec<_>>()));
    }
    let first = &asset.materials[asset.primitives[levels[0].1].material];
    let image = |index: Option<usize>, what: &str| -> Result<Image, String> {
        let index = index.ok_or_else(|| format!("no {what} map"))?;
        asset.images[index].decode()
    };
    let base = image(first.base_color_texture, "base colour")?;
    let normal = image(first.normal_texture, "normal")?;
    let orm = image(first.metallic_roughness_texture.or(first.occlusion_texture), "occlusion-roughness-metalness")?;
    for (level, p) in &levels {
        let m = &asset.materials[asset.primitives[*p].material];
        if (m.base_color_texture, m.normal_texture, m.metallic_roughness_texture)
            != (first.base_color_texture, first.normal_texture, first.metallic_roughness_texture)
        {
            return Err(format!("lod{level}: its maps are not lod0's"));
        }
    }
    let (width, height) = (base.width, base.height);
    let fit = |image: Image, what: &str| -> Result<Vec<u8>, String> {
        if (image.width, image.height) == (width, height) {
            Ok(image.rgba)
        } else {
            Err(format!("the {what} map is {}×{}, the base colour {width}×{height}", image.width, image.height))
        }
    };
    let mut orm = fit(orm, "occlusion-roughness-metalness")?;
    // Its alpha is how much light passes in (none: stone and wood).
    for texel in orm.as_chunks_mut::<4>().0 {
        texel[3] = 0;
    }
    let textures = Textures { width, height, base_color: base.rgba, normal: fit(normal, "normal")?, orm };

    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut lo = V3::splat(f32::MAX);
    let mut hi = V3::splat(f32::MIN);
    for (level, p) in &levels {
        let primitive = &asset.primitives[*p];
        let normals = primitive.normals.as_ref().ok_or_else(|| format!("lod{level}: no normals"))?;
        if primitive.uvs.len() != primitive.positions.len() {
            return Err(format!("lod{level}: no texture coordinates"));
        }
        let start = vertices.len() as u32;
        for ((&p, &n), &uv) in primitive.positions.iter().zip(normals).zip(&primitive.uvs) {
            if uv.iter().any(|c| !(-UV_SLACK..=1.0 + UV_SLACK).contains(c)) {
                return Err(format!("lod{level}: texture coordinates {uv:?} outside 0..1"));
            }
            lo = lo.min(p);
            hi = hi.max(p);
            vertices.push(Vertex {
                position: p.to_array(),
                normal: n.normalize().to_array(),
                tangent: [0.0; 4],
                uv: uv.map(|c| c.clamp(0.0, 1.0)),
                joints: [0; 4],
                weights: [255, 0, 0, 0],
                decal_uv: [0.0; 2],
                decal_fade: 0.0,
                material: *level as u32 | (NO_DECAL as u32) << 8 | TEXTURED,
                centre: p.to_array(),
            });
        }
        indices.extend(primitive.indices.iter().map(|i| i + start));
    }
    let materials = levels
        .iter()
        .map(|(level, _)| Material { name: format!("lod{level}"), roughness: 1.0, outline_width: 0.0, ..Material::default() })
        .collect();
    let report = Report {
        vertices: vertices.len(),
        triangles: indices.len() / 3,
        ..Report::default()
    };
    Ok(Baked {
        name: name.to_owned(),
        vertices,
        indices,
        skeleton: Skeleton { bones: vec![Bone { name: "root".into(), parent: None, at: V3::ZERO }] },
        materials,
        atlas: Atlas::empty(),
        textures: Some(textures),
        decal_rects: Vec::new(),
        bounds: (lo, hi),
        cloth: None,
        groom: None,
        slings: Vec::new(),
        far: None,
        report,
    })
}

/// A scan's levels of detail in `baked` (as [`bake`] lays them out, and an asset keeps them),
/// finest first: each level's vertices and its indices (into all of `baked.vertices`).
pub fn levels(baked: &Baked) -> Vec<(Range<usize>, Range<usize>)> {
    let mut out: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    for (i, v) in baked.vertices.iter().enumerate() {
        let level = v.material_index() as usize;
        if out.len() <= level {
            out.resize(level + 1, (i..i, 0..0));
        }
        out[level].0.end = i + 1;
    }
    let mut at = 0;
    for level in &mut out {
        let start = at;
        while at < baked.indices.len() && level.0.contains(&(baked.indices[at] as usize)) {
            at += 3;
        }
        level.1 = start..at;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scan GLB of `levels` triangles, one level each (its material `<prefix><k>`), all
    /// sampling one 4×4 image.
    fn scan(levels: usize, prefix: &str) -> Vec<u8> {
        let png = {
            let mut out = Vec::new();
            let mut encoder = png::Encoder::new(&mut out, 4, 4);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().unwrap().write_image_data(&[200u8; 64]).unwrap();
            out
        };
        let mut blob: Vec<u8> = Vec::new();
        let mut views = Vec::new();
        let mut accessors = Vec::new();
        let mut push = |blob: &mut Vec<u8>, bytes: &[u8]| {
            while blob.len() % 4 != 0 {
                blob.push(0);
            }
            views.push(serde_json::json!({"buffer": 0, "byteOffset": blob.len(), "byteLength": bytes.len()}));
            blob.extend_from_slice(bytes);
            views.len() - 1
        };
        let mut meshes = Vec::new();
        for k in 0..levels {
            let y = k as f32;
            let p: Vec<f32> = vec![0.0, y, 0.0, 1.0, y, 0.0, 0.0, y + 1.0, 0.0];
            let n: Vec<f32> = [0.0, 0.0, 1.0].repeat(3);
            let uv: Vec<f32> = vec![0.0, 1.0, 1.0, 1.0, 0.0, 0.0];
            let idx: Vec<u32> = vec![0, 1, 2];
            let base = accessors.len();
            for (bytes, kind, component, count) in [
                (bytemuck::cast_slice::<f32, u8>(&p).to_vec(), "VEC3", 5126, 3),
                (bytemuck::cast_slice::<f32, u8>(&n).to_vec(), "VEC3", 5126, 3),
                (bytemuck::cast_slice::<f32, u8>(&uv).to_vec(), "VEC2", 5126, 3),
                (bytemuck::cast_slice::<u32, u8>(&idx).to_vec(), "SCALAR", 5125, 3),
            ] {
                let view = push(&mut blob, &bytes);
                accessors.push(serde_json::json!({"bufferView": view, "componentType": component, "count": count, "type": kind}));
            }
            meshes.push(serde_json::json!({"name": format!("lod{k}"), "primitives": [{
                "attributes": {"POSITION": base, "NORMAL": base + 1, "TEXCOORD_0": base + 2},
                "indices": base + 3, "material": k}]}));
        }
        let image = push(&mut blob, &png);
        let materials: Vec<_> = (0..levels)
            .map(|k| serde_json::json!({"name": format!("{prefix}{k}"),
                "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 2}},
                "normalTexture": {"index": 1}, "occlusionTexture": {"index": 2}}))
            .collect();
        let doc = serde_json::json!({
            "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": (0..levels).collect::<Vec<_>>()}],
            "nodes": (0..levels).map(|k| serde_json::json!({"name": format!("lod{k}"), "mesh": k})).collect::<Vec<_>>(),
            "meshes": meshes, "materials": materials,
            "textures": [{"source": 0}, {"source": 0}, {"source": 0}],
            "images": [{"bufferView": image, "mimeType": "image/png"}],
            "accessors": accessors, "bufferViews": views, "buffers": [{"byteLength": blob.len()}],
        });
        let mut json = serde_json::to_vec(&doc).unwrap();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        while blob.len() % 4 != 0 {
            blob.push(0);
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&((12 + 8 + json.len() + 8 + blob.len()) as u32).to_le_bytes());
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&json);
        out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&blob);
        out
    }

    #[test]
    fn a_scan_keeps_its_levels_apart_and_its_maps() {
        let baked = bake("rock", &scan(3, "lod")).expect("bakes");
        assert_eq!(baked.materials.len(), 3);
        let levels = levels(&baked);
        assert_eq!(levels, vec![(0..3, 0..3), (3..6, 3..6), (6..9, 6..9)]);
        let textures = baked.textures.as_ref().expect("its maps");
        assert_eq!((textures.width, textures.height), (4, 4));
        assert!(textures.orm.chunks(4).all(|t| t[3] == 0), "nothing passes into stone");
        assert!(baked.vertices.iter().all(|v| v.material & TEXTURED != 0));
        // Packed and read back, its levels are the same.
        let packed = crate::asset::write(&baked, 0, None).expect("packs");
        let read = crate::asset::read(&packed).expect("reads");
        assert_eq!(super::levels(&read), levels);
    }

    #[test]
    fn a_glb_without_levels_is_refused() {
        assert!(bake("x", &scan(1, "bark")).is_err());
    }
}
