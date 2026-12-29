//! A made thing as the game's model: glTF binary, as `integra_model::gltf` reads it. The rules are the ones the
//! game's offline tools write by: metres, +y up; positions, normals and coordinates in 16 bits (floats where a
//! skin moves them); maps at full chroma, a normal map's green up the image, occlusion in red beside
//! roughness and metalness.

use std::collections::HashMap;

use integra_model::bake::Textures;
use integra_model::math::V3;
use serde_json::{Value, json};

use crate::bake::Baked;
use crate::skin::Skin;

/// How well a map is kept, of a hundred.
const COLOUR: u8 = 90;
const DIRECTIONS: u8 = 95;
const FACTORS: u8 = 92;

/// A joint at rest: its name, where it is in the thing, and the one it hangs from.
#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub name: String,
    pub at: [f32; 3],
    pub parent: Option<String>,
}

/// What is written of a thing.
pub struct Model<'a> {
    pub name: &'a str,
    /// What made it, for whoever finds the file.
    pub generator: &'a str,
    pub joints: &'a [Joint],
    /// The names of its materials, and which each surface goes in.
    pub materials: &'a [String],
    pub of: &'a [usize],
    /// Of the materials, those drawn from both sides.
    pub two_sided: &'a [String],
}

/// The maps as files: colour, normal, occlusion-roughness-metalness.
pub fn pictures(maps: &Textures) -> Result<[Vec<u8>; 3], String> {
    let jpeg = |rgba: &[u8], quality: u8| {
        let rgb: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|t| [t[0], t[1], t[2]]).collect();
        let mut out = Vec::new();
        let mut encoder = jpeg_encoder::Encoder::new(&mut out, quality);
        encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
        encoder.set_optimized_huffman_tables(true);
        let side = |v: u32| u16::try_from(v).map_err(|_| format!("a map of {v} texels a side is no JPEG"));
        encoder.encode(&rgb, side(maps.width)?, side(maps.height)?, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
        Ok::<_, String>(out)
    };
    Ok([jpeg(&maps.base_color, COLOUR)?, jpeg(&maps.normal, DIRECTIONS)?, jpeg(&maps.orm, FACTORS)?])
}

struct File {
    blob: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl File {
    fn view(&mut self, bytes: &[u8], more: Value) -> usize {
        self.blob.resize(self.blob.len().next_multiple_of(4), 0);
        let mut view = json!({"buffer": 0, "byteOffset": self.blob.len(), "byteLength": bytes.len()});
        view.as_object_mut().expect("one").extend(more.as_object().cloned().unwrap_or_default());
        self.blob.extend(bytes);
        self.views.push(view);
        self.views.len() - 1
    }

    fn array(&mut self, bytes: &[u8], view: Value, accessor: Value) -> usize {
        let mut accessor = accessor;
        accessor["bufferView"] = json!(self.view(bytes, view));
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }

    /// 16-bit triples, padded to four.
    fn triples(&mut self, of: &[[i16; 3]], bounds: bool) -> usize {
        let bytes: Vec<u8> = of.iter().flat_map(|[x, y, z]| [*x, *y, *z, 0]).flat_map(i16::to_le_bytes).collect();
        let mut accessor = json!({"componentType": 5122, "normalized": true, "count": of.len(), "type": "VEC3"});
        if bounds {
            accessor["min"] = json!(std::array::from_fn::<_, 3, _>(|k| of.iter().map(|p| p[k]).min()));
            accessor["max"] = json!(std::array::from_fn::<_, 3, _>(|k| of.iter().map(|p| p[k]).max()));
        }
        self.array(&bytes, json!({"target": 34962, "byteStride": 8}), accessor)
    }
}

/// The vertices of one material: a corner's place, facing and coordinates each once.
#[derive(Default)]
struct Corners {
    seen: HashMap<([u32; 3], [i16; 3], [u16; 2]), u32>,
    /// Per vertex, the skin's point, its facing and its coordinates.
    points: Vec<(u32, [i16; 3], [u16; 2])>,
    triangles: Vec<u32>,
}

/// `skin` and its maps as a `.glb`'s bytes.
pub fn write(model: &Model, skin: &Skin, baked: &Baked, pictures: &[Vec<u8>; 3]) -> Result<Vec<u8>, String> {
    let mut parts: Vec<Corners> = model.materials.iter().map(|_| Corners::default()).collect();
    for t in 0..skin.triangles.len() {
        let part = &mut parts[model.of[skin.surface[t] as usize]];
        for k in 0..3 {
            let i = skin.triangles[t][k];
            let normal = skin.normals[t][k].to_array().map(|v| (v * 32767.0).round() as i16);
            let uv = baked.laid.uv[t][k].map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16);
            let place = skin.points[i as usize].to_array().map(f32::to_bits);
            let next = part.points.len() as u32;
            let at = *part.seen.entry((place, normal, uv)).or_insert(next);
            if at == next {
                part.points.push((i, normal, uv));
            }
            part.triangles.push(at);
        }
    }
    if let Some(none) = model.two_sided.iter().find(|m| !model.materials.contains(m)) {
        return Err(format!("nothing is of the material `{none}`, to be drawn from both sides"));
    }
    let mut file = File { blob: Vec::new(), views: Vec::new(), accessors: Vec::new() };
    let joints: Vec<Joint> = if model.joints.is_empty() { vec![Joint { name: "root".into(), at: [0.0; 3], parent: None }] } else { model.joints.to_vec() };
    let index = |name: &str| joints.iter().position(|j| j.name == name).ok_or_else(|| format!("there is no joint `{name}`"));
    let parents = joints.iter().map(|j| j.parent.as_deref().map(index).transpose()).collect::<Result<Vec<_>, _>>()?;
    let mut nodes: Vec<Value> = joints
        .iter()
        .zip(&parents)
        .map(|(j, parent)| {
            let from = parent.map_or([0.0; 3], |p| joints[p].at);
            json!({"name": j.name, "translation": std::array::from_fn::<f32, 3, _>(|k| j.at[k] - from[k])})
        })
        .collect();
    let mut roots: Vec<usize> = (0..joints.len()).filter(|i| parents[*i].is_none()).collect();
    let children = |of: usize| (0..joints.len()).filter(|i| parents[*i] == Some(of)).collect::<Vec<_>>();
    let mut under: Vec<Vec<usize>> = (0..joints.len()).map(children).collect();
    let skinned = !skin.rides.is_empty();
    let (lo, hi) = skin.size();
    let middle = (lo + hi) * 0.5;
    let half = (hi - lo).max_element().max(2e-6) * 0.5;
    let mesh = nodes.len();
    if skinned {
        roots.push(mesh);
        nodes.push(json!({"name": model.name, "mesh": 0, "skin": 0}));
    } else {
        let at = middle - V3::from(joints[0].at);
        under[0].push(mesh);
        nodes.push(json!({"name": model.name, "mesh": 0, "translation": at.to_array(), "scale": [half, half, half]}));
    }
    for (node, under) in nodes.iter_mut().zip(under).filter(|(_, u)| !u.is_empty()) {
        node["children"] = json!(under);
    }
    let mut primitives = Vec::new();
    for (m, part) in parts.iter().enumerate() {
        if part.points.is_empty() {
            return Err(format!("nothing is of the material `{}`", model.materials[m]));
        }
        let place = |i: u32| skin.points[i as usize];
        let count = part.points.len();
        let mut attributes = json!({});
        attributes["POSITION"] = json!(if skinned {
            let bytes: Vec<u8> = part.points.iter().flat_map(|(i, ..)| place(*i).to_array()).flat_map(f32::to_le_bytes).collect();
            let ends = |pick: fn(f32, f32) -> f32| std::array::from_fn::<f32, 3, _>(|k| part.points.iter().map(|(i, ..)| place(*i).to_array()[k]).reduce(pick).expect("some"));
            let accessor = json!({"componentType": 5126, "count": count, "type": "VEC3", "min": ends(f32::min), "max": ends(f32::max)});
            file.array(&bytes, json!({"target": 34962}), accessor)
        } else {
            let at = |i: u32| ((place(i) - middle) * (32767.0 / half)).to_array().map(|v| v.round().clamp(-32767.0, 32767.0) as i16);
            file.triples(&part.points.iter().map(|(i, ..)| at(*i)).collect::<Vec<_>>(), true)
        });
        attributes["NORMAL"] = json!(file.triples(&part.points.iter().map(|(_, n, _)| *n).collect::<Vec<_>>(), false));
        let uv: Vec<u8> = part.points.iter().flat_map(|(.., uv)| *uv).flat_map(u16::to_le_bytes).collect();
        attributes["TEXCOORD_0"] = json!(file.array(&uv, json!({"target": 34962}), json!({"componentType": 5123, "normalized": true, "count": count, "type": "VEC2"})));
        if skinned {
            let (mut on, mut much) = (Vec::with_capacity(count * 4), Vec::with_capacity(count * 4));
            for (i, ..) in &part.points {
                let (j, w) = shares(&skin.rides[*i as usize]);
                on.extend(j);
                much.extend(w);
            }
            attributes["JOINTS_0"] = json!(file.array(&on, json!({"target": 34962}), json!({"componentType": 5121, "count": count, "type": "VEC4"})));
            attributes["WEIGHTS_0"] = json!(file.array(&much, json!({"target": 34962}), json!({"componentType": 5121, "normalized": true, "count": count, "type": "VEC4"})));
        }
        let (wide, bytes): (u32, Vec<u8>) = if count <= 65535 {
            (5123, part.triangles.iter().flat_map(|i| (*i as u16).to_le_bytes()).collect())
        } else {
            (5125, part.triangles.iter().flat_map(|i| i.to_le_bytes()).collect())
        };
        let indices = file.array(&bytes, json!({"target": 34963}), json!({"componentType": wide, "count": part.triangles.len(), "type": "SCALAR"}));
        primitives.push(json!({"attributes": attributes, "material": m, "indices": indices}));
    }
    let mut bound = json!({"joints": (0..joints.len()).collect::<Vec<_>>(), "skeleton": 0});
    if skinned {
        let bytes: Vec<u8> = joints
            .iter()
            .flat_map(|j| [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -j.at[0], -j.at[1], -j.at[2], 1.0])
            .flat_map(f32::to_le_bytes)
            .collect();
        bound["inverseBindMatrices"] = json!(file.array(&bytes, json!({}), json!({"componentType": 5126, "count": joints.len(), "type": "MAT4"})));
    }
    let images: Vec<Value> = ["base", "normal", "orm"]
        .iter()
        .zip(pictures)
        .map(|(what, bytes)| json!({"name": format!("{}-{what}", model.name), "mimeType": "image/jpeg", "bufferView": file.view(bytes, json!({}))}))
        .collect();
    let materials: Vec<Value> = model
        .materials
        .iter()
        .map(|name| {
            let mut material = json!({
                "name": name,
                "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 2}, "metallicFactor": 1.0, "roughnessFactor": 1.0},
                "normalTexture": {"index": 1},
                "occlusionTexture": {"index": 2},
            });
            if model.two_sided.contains(name) {
                material["doubleSided"] = json!(true);
            }
            material
        })
        .collect();
    file.blob.resize(file.blob.len().next_multiple_of(4), 0);
    let doc = json!({
        "asset": {"version": "2.0", "generator": model.generator},
        "scene": 0,
        "scenes": [{"nodes": roots}],
        "nodes": nodes,
        "meshes": [{"name": model.name, "primitives": primitives}],
        "skins": [bound],
        "materials": materials,
        "images": images,
        "textures": [{"source": 0, "sampler": 0}, {"source": 1, "sampler": 0}, {"source": 2, "sampler": 0}],
        "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 33071, "wrapT": 33071}],
        "extensionsUsed": ["KHR_mesh_quantization"],
        "extensionsRequired": ["KHR_mesh_quantization"],
        "accessors": file.accessors,
        "bufferViews": file.views,
        "buffers": [{"byteLength": file.blob.len()}],
    });
    let mut text = doc.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut out = Vec::with_capacity(28 + text.len() + file.blob.len());
    out.extend(b"glTF");
    out.extend([2, 28 + text.len() as u32 + file.blob.len() as u32].into_iter().flat_map(u32::to_le_bytes));
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(text);
    out.extend((file.blob.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(file.blob);
    Ok(out)
}

/// The four joints a point rides most, their shares as bytes that come to 255.
fn shares(of: &[(u16, f32)]) -> ([u8; 4], [u8; 4]) {
    let mut of = of.to_vec();
    of.sort_by(|a, b| b.1.total_cmp(&a.1));
    of.truncate(4);
    let all: f32 = of.iter().map(|(_, w)| w).sum();
    let (mut on, mut much) = ([0u8; 4], [0u8; 4]);
    for (k, (j, w)) in of.iter().enumerate() {
        (on[k], much[k]) = (*j as u8, (w / all * 255.0).round() as u8);
    }
    let sum: i32 = much.iter().map(|w| i32::from(*w)).sum();
    much[0] = (i32::from(much[0]) + 255 - sum) as u8;
    (on, much)
}
