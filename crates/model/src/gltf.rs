//! Imported meshes: the subset of glTF 2.0 binary (`.glb`) a skinned, morphable character needs,
//! and a static one (a scan: no joints, `crate::scan`).
//!
//! Read: every node with a `mesh` (its primitives, in triangles, moved by the node's transform);
//! attributes `POSITION`, `NORMAL`, `TEXCOORD_0`, `JOINTS_0`, `WEIGHTS_0` in any component type
//! glTF allows (normalised integers included, `KHR_mesh_quantization`, sparse accessors); morph
//! targets (`POSITION` deltas) named by `mesh.extras.targetNames`; the skin's joints (by node
//! name; a joint's rest position is its node's world translation, its rest orientation is taken
//! as the identity, as everywhere in this crate); materials (base colour factor and texture,
//! metallic-roughness, normal and occlusion textures, `alphaMode`, `doubleSided`,
//! `extras.subsurface`); images embedded in the binary chunk (PNG or JPEG), kept encoded until a
//! bake needs them.
//!
//! Two extensions of our own: `mesh.extras.jointTargets`, per target name, a model-space offset
//! per skin joint, so a morph that makes the body taller also moves its joints (without it the
//! joints stay where the rest pose has them); and `mesh.extras.groom`, a coat of strands rooted on
//! the mesh's skin ([`MeshGroom`]).

use std::collections::HashMap;

use serde_json::Value;

use crate::math::V3;

/// A decoded image, 8-bit RGBA, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// An image file as stored: PNG or JPEG bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct EncodedImage {
    pub name: String,
    pub bytes: Vec<u8>,
}

impl EncodedImage {
    pub fn decode(&self) -> Result<Image, String> {
        decode_image(&self.bytes).map_err(|e| format!("image `{}`: {e}", self.name))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshMaterial {
    pub name: String,
    /// Linear RGBA factor (multiplies the texture).
    pub base_color: [f32; 4],
    /// Indices into [`MeshAsset::images`].
    pub base_color_texture: Option<usize>,
    pub metallic_roughness_texture: Option<usize>,
    pub normal_texture: Option<usize>,
    pub occlusion_texture: Option<usize>,
    pub metallic: f32,
    pub roughness: f32,
    /// How much light enters the surface (skin), 0..1, from `extras.subsurface`.
    pub subsurface: f32,
    /// A clear layer over it and that layer's roughness (`extras.coat`, `extras.coatRoughness`):
    /// recipe materials that tint this one and give no `coat` take these.
    pub coat: f32,
    pub coat_roughness: f32,
    /// Cut out where the base colour's alpha is below this (`alphaMode: MASK`).
    pub alpha_cutoff: Option<f32>,
    pub double_sided: bool,
}

/// One primitive: triangles of one material.
#[derive(Clone, Debug, PartialEq)]
pub struct Primitive {
    pub material: usize,
    pub positions: Vec<V3>,
    pub normals: Option<Vec<V3>>,
    pub uvs: Vec<[f32; 2]>,
    /// Indices into [`MeshAsset::joints`], with weights summing to 1.
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
    /// Per morph target (in [`MeshAsset::morphs`] order): the vertices it moves and by how much.
    pub morphs: Vec<Vec<(u32, V3)>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub name: String,
    pub parent: Option<usize>,
    /// Rest position, model space.
    pub at: V3,
}

/// A parsed `.glb`.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshAsset {
    pub primitives: Vec<Primitive>,
    /// Parents before children.
    pub joints: Vec<Joint>,
    pub materials: Vec<MeshMaterial>,
    pub images: Vec<EncodedImage>,
    /// Morph target names.
    pub morphs: Vec<String>,
    /// Per morph, per joint: how far a full-weight morph moves the joint.
    pub joint_morphs: Vec<Vec<V3>>,
    /// Named groups of morph targets (`mesh.extras.targetGroups`: group → target names), e.g.
    /// `body`, `face` and `expression`: what [`crate::appeal`] measures distinctiveness over.
    pub groups: Vec<(String, Vec<String>)>,
    /// The coat of strands its mesh carries (`mesh.extras.groom`), if any.
    pub groom: Option<MeshGroom>,
}

/// A coat of strands an imported mesh carries (`mesh.extras.groom`, one of our own): locks rooted
/// on its skin, each grown into strands at load as a head's hair is ([`crate::hair::Groom`]).
/// The extras name the groom's material, strand width, level-of-detail size and point spacing,
/// and accessors (one element per lock unless said):
///
/// - `counts` (SCALAR): points per lock; `points` (VEC3): every lock's points one after another,
///   root first, bind space;
/// - `normals` (VEC3): out of the skin at the lock's root (the lock's depth is along it);
/// - `shape` (VEC4): width at the root (metres), taper, clump (0..1 each), wave (metres at the
///   tip); `spread` (VEC2): roundness and how unevenly its tips end (0..1 each);
/// - `strands` (SCALAR): strands grown in it;
/// - `root`, `tip` (VEC3): linear RGB at its root and at its tip;
/// - `joints` (VEC2, integers): the skin's joints it moves with (its strongest under the root,
///   and the one it blends towards); `blend` (VEC2): the second joint's weight at the root and
///   at the tip.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshGroom {
    /// Its material ([`MeshAsset::materials`]): roughness, transmission and tint.
    pub material: usize,
    /// Strand width at the root, metres.
    pub width: f32,
    /// See [`crate::hair::Groom::detail`] and [`crate::hair::Groom::segment`].
    pub detail: f32,
    pub segment: f32,
    pub locks: Vec<MeshLock>,
}

/// One lock of a [`MeshGroom`].
#[derive(Clone, Debug, PartialEq)]
pub struct MeshLock {
    pub points: Vec<V3>,
    pub normal: V3,
    pub width: f32,
    pub taper: f32,
    pub clump: f32,
    pub wave: f32,
    pub round: f32,
    pub stagger: f32,
    pub strands: u16,
    pub root: [f32; 3],
    pub tip: [f32; 3],
    /// Indices into [`MeshAsset::joints`].
    pub joints: [usize; 2],
    pub blend: [f32; 2],
}

/// The most points a lock of a [`MeshGroom`] may have.
pub const MAX_LOCK_POINTS: usize = 32;

impl MeshAsset {
    pub fn morph(&self, name: &str) -> Option<usize> {
        self.morphs.iter().position(|m| m == name)
    }

    pub fn material(&self, name: &str) -> Option<usize> {
        self.materials.iter().position(|m| m.name == name)
    }

    /// Joint rest positions with morph `weights` (one per [`MeshAsset::morphs`]) applied.
    pub fn joint_positions(&self, weights: &[f32]) -> Vec<V3> {
        let mut at: Vec<V3> = self.joints.iter().map(|j| j.at).collect();
        for (morph, &w) in self.joint_morphs.iter().zip(weights) {
            if w != 0.0 {
                for (p, d) in at.iter_mut().zip(morph) {
                    *p += *d * w;
                }
            }
        }
        at
    }

    pub fn triangles(&self) -> usize {
        self.primitives.iter().map(|p| p.indices.len() / 3).sum()
    }
}

/// Parse a glTF 2.0 binary.
pub fn parse_glb(bytes: &[u8]) -> Result<MeshAsset, String> {
    let u32_at = |o: usize| -> Result<u32, String> {
        bytes.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or("truncated file".to_string())
    };
    if bytes.len() < 20 || &bytes[0..4] != b"glTF" {
        return Err("not a glTF binary (.glb)".into());
    }
    if u32_at(4)? != 2 {
        return Err(format!("glTF container version {}; only 2 is supported", u32_at(4)?));
    }
    let mut json = None;
    let mut bin: &[u8] = &[];
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let (len, kind) = (u32_at(at)? as usize, u32_at(at + 4)?);
        let chunk = bytes.get(at + 8..at + 8 + len).ok_or("truncated chunk")?;
        match kind {
            0x4E4F534A => json = Some(chunk),
            0x004E4942 => bin = chunk,
            _ => {}
        }
        at += 8 + len.div_ceil(4) * 4;
    }
    let json = json.ok_or("no JSON chunk")?;
    let doc: Value = serde_json::from_slice(json).map_err(|e| format!("glTF JSON: {e}"))?;
    Doc { doc: &doc, bin }.asset()
}

struct Doc<'a> {
    doc: &'a Value,
    bin: &'a [u8],
}

fn arr<'v>(v: &'v Value, key: &str) -> &'v [Value] {
    v.get(key).and_then(Value::as_array).map_or(&[], |a| a.as_slice())
}

fn idx(v: &Value, key: &str) -> Option<usize> {
    v.get(key).and_then(Value::as_u64).map(|i| i as usize)
}

fn num(v: &Value, key: &str, default: f32) -> f32 {
    v.get(key).and_then(Value::as_f64).map_or(default, |x| x as f32)
}

fn floats(v: &Value, key: &str) -> Option<Vec<f32>> {
    v.get(key)?.as_array()?.iter().map(|x| x.as_f64().map(|f| f as f32)).collect()
}

type Mat4 = [f32; 16];

fn mat_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut m = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            m[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    m
}

fn transform_point(m: &Mat4, p: V3) -> V3 {
    V3::new(
        m[0] * p.x + m[4] * p.y + m[8] * p.z + m[12],
        m[1] * p.x + m[5] * p.y + m[9] * p.z + m[13],
        m[2] * p.x + m[6] * p.y + m[10] * p.z + m[14],
    )
}

fn transform_vector(m: &Mat4, v: V3) -> V3 {
    V3::new(
        m[0] * v.x + m[4] * v.y + m[8] * v.z,
        m[1] * v.x + m[5] * v.y + m[9] * v.z,
        m[2] * v.x + m[6] * v.y + m[10] * v.z,
    )
}

const IDENTITY: Mat4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

fn local_matrix(node: &Value) -> Mat4 {
    if let Some(m) = floats(node, "matrix").filter(|m| m.len() == 16) {
        let mut out = [0.0; 16];
        out.copy_from_slice(&m);
        return out;
    }
    let t = floats(node, "translation").filter(|v| v.len() == 3).unwrap_or(vec![0.0; 3]);
    let r = floats(node, "rotation").filter(|v| v.len() == 4).unwrap_or(vec![0.0, 0.0, 0.0, 1.0]);
    let s = floats(node, "scale").filter(|v| v.len() == 3).unwrap_or(vec![1.0; 3]);
    let (x, y, z, w) = (r[0], r[1], r[2], r[3]);
    let rot = [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + z * w),
        2.0 * (x * z - y * w),
        2.0 * (x * y - z * w),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z + x * w),
        2.0 * (x * z + y * w),
        2.0 * (y * z - x * w),
        1.0 - 2.0 * (x * x + y * y),
    ];
    [
        rot[0] * s[0],
        rot[1] * s[0],
        rot[2] * s[0],
        0.0,
        rot[3] * s[1],
        rot[4] * s[1],
        rot[5] * s[1],
        0.0,
        rot[6] * s[2],
        rot[7] * s[2],
        rot[8] * s[2],
        0.0,
        t[0],
        t[1],
        t[2],
        1.0,
    ]
}

impl Doc<'_> {
    fn view(&self, index: usize) -> Result<(&[u8], usize), String> {
        let view = arr(self.doc, "bufferViews").get(index).ok_or(format!("bufferView {index} missing"))?;
        if idx(view, "buffer") != Some(0) {
            return Err("only the binary chunk's buffer (0) is supported".into());
        }
        let offset = idx(view, "byteOffset").unwrap_or(0);
        let len = idx(view, "byteLength").ok_or("bufferView without byteLength")?;
        let data = self.bin.get(offset..offset + len).ok_or(format!("bufferView {index} outside the buffer"))?;
        Ok((data, idx(view, "byteStride").unwrap_or(0)))
    }

    /// An accessor's elements as `f32`s (normalised integers mapped to 0..1 / -1..1), `n` per element.
    fn read(&self, index: usize) -> Result<(Vec<f32>, usize), String> {
        let a = arr(self.doc, "accessors").get(index).ok_or(format!("accessor {index} missing"))?;
        let count = idx(a, "count").ok_or("accessor without count")?;
        let n = match a.get("type").and_then(Value::as_str) {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            Some("MAT4") => 16,
            other => return Err(format!("accessor type {other:?} unsupported")),
        };
        let ctype = idx(a, "componentType").ok_or("accessor without componentType")?;
        let normalized = a.get("normalized").and_then(Value::as_bool).unwrap_or(false);
        let mut out = vec![0.0f32; count * n];
        if let Some(view) = idx(a, "bufferView") {
            let offset = idx(a, "byteOffset").unwrap_or(0);
            let (data, stride) = self.view(view)?;
            decode_components(data, offset, stride, ctype, normalized, count, n, &mut out)?;
        }
        if let Some(sparse) = a.get("sparse") {
            let k = idx(sparse, "count").ok_or("sparse without count")?;
            let ind = sparse.get("indices").ok_or("sparse without indices")?;
            let val = sparse.get("values").ok_or("sparse without values")?;
            let mut indices = vec![0.0f32; k];
            let (data, _) = self.view(idx(ind, "bufferView").ok_or("sparse indices without bufferView")?)?;
            let ictype = idx(ind, "componentType").ok_or("sparse indices without componentType")?;
            decode_integers(data, idx(ind, "byteOffset").unwrap_or(0), ictype, k, &mut indices)?;
            let mut values = vec![0.0f32; k * n];
            let (data, _) = self.view(idx(val, "bufferView").ok_or("sparse values without bufferView")?)?;
            decode_components(data, idx(val, "byteOffset").unwrap_or(0), 0, ctype, normalized, k, n, &mut values)?;
            for (j, &i) in indices.iter().enumerate() {
                let i = i as usize;
                if i >= count {
                    return Err("sparse index out of range".into());
                }
                out[i * n..(i + 1) * n].copy_from_slice(&values[j * n..(j + 1) * n]);
            }
        }
        Ok((out, n))
    }

    fn read_v3(&self, index: usize) -> Result<Vec<V3>, String> {
        let (v, n) = self.read(index)?;
        if n != 3 {
            return Err("expected a VEC3 accessor".into());
        }
        Ok(v.as_chunks::<3>().0.iter().map(|c| V3::new(c[0], c[1], c[2])).collect())
    }

    fn asset(&self) -> Result<MeshAsset, String> {
        let doc = self.doc;
        let nodes = arr(doc, "nodes");
        let mut parent = vec![None; nodes.len()];
        for (i, node) in nodes.iter().enumerate() {
            for c in arr(node, "children") {
                if let Some(c) = c.as_u64().map(|c| c as usize).filter(|&c| c < nodes.len()) {
                    parent[c] = Some(i);
                }
            }
        }
        // How many nodes stand above each: a tree, so fewer than there are.
        let mut depth = vec![0; nodes.len()];
        for n in 0..nodes.len() {
            let mut up = parent[n];
            while let Some(p) = up {
                if depth[n] == nodes.len() {
                    return Err(format!("node {n} is its own ancestor"));
                }
                depth[n] += 1;
                up = parent[p];
            }
        }
        // World matrices, parents before children.
        let mut order: Vec<usize> = (0..nodes.len()).collect();
        order.sort_by_key(|&n| depth[n]);
        let mut worlds: Vec<Mat4> = nodes.iter().map(local_matrix).collect();
        for n in order {
            if let Some(p) = parent[n] {
                worlds[n] = mat_mul(&worlds[p], &worlds[n]);
            }
        }

        // Joints: every node any skin names, ordered parents first.
        let skins = arr(doc, "skins");
        let mut joint_nodes: Vec<usize> = Vec::new();
        for skin in skins {
            for j in arr(skin, "joints") {
                let j = j.as_u64().ok_or("bad skin joint")? as usize;
                if j >= nodes.len() {
                    return Err(format!("skin joint {j} is not a node"));
                }
                if !joint_nodes.contains(&j) {
                    joint_nodes.push(j);
                }
            }
        }
        joint_nodes.sort_by_key(|&n| (depth[n], n));
        let joint_of_node: HashMap<usize, usize> = joint_nodes.iter().enumerate().map(|(j, &n)| (n, j)).collect();
        let mut joints = Vec::new();
        for &n in &joint_nodes {
            let name = nodes[n].get("name").and_then(Value::as_str).map_or(format!("joint{n}"), str::to_string);
            let mut up = parent[n];
            while let Some(p) = up {
                if joint_of_node.contains_key(&p) {
                    break;
                }
                up = parent[p];
            }
            let m = worlds[n];
            joints.push(Joint { name, parent: up.map(|p| joint_of_node[&p]), at: V3::new(m[12], m[13], m[14]) });
        }
        let mut names = HashMap::new();
        for j in &joints {
            if names.insert(j.name.clone(), ()).is_some() {
                return Err(format!("two joints are named `{}`", j.name));
            }
        }

        // Images and materials.
        let mut images = Vec::new();
        for (i, image) in arr(doc, "images").iter().enumerate() {
            let view = idx(image, "bufferView")
                .ok_or(format!("image {i}: only images embedded in the .glb are supported (no external URIs)"))?;
            let name = image.get("name").and_then(Value::as_str).map_or(format!("image{i}"), str::to_string);
            images.push(EncodedImage { name, bytes: self.view(view)?.0.to_vec() });
        }
        let textures = arr(doc, "textures");
        let texture = |info: Option<&Value>| -> Option<usize> {
            let t = idx(info?, "index")?;
            idx(textures.get(t)?, "source").filter(|&s| s < images.len())
        };
        let mut materials = Vec::new();
        for (i, m) in arr(doc, "materials").iter().enumerate() {
            let pbr = m.get("pbrMetallicRoughness");
            let base = pbr.and_then(|p| floats(p, "baseColorFactor")).filter(|f| f.len() == 4).unwrap_or(vec![1.0; 4]);
            let alpha_cutoff = match m.get("alphaMode").and_then(Value::as_str) {
                Some("MASK") => Some(num(m, "alphaCutoff", 0.5)),
                Some("BLEND") => Some(0.5),
                _ => None,
            };
            materials.push(MeshMaterial {
                name: m.get("name").and_then(Value::as_str).map_or(format!("material{i}"), str::to_string),
                base_color: [base[0], base[1], base[2], base[3]],
                base_color_texture: texture(pbr.and_then(|p| p.get("baseColorTexture"))),
                metallic_roughness_texture: texture(pbr.and_then(|p| p.get("metallicRoughnessTexture"))),
                normal_texture: texture(m.get("normalTexture")),
                occlusion_texture: texture(m.get("occlusionTexture")),
                metallic: pbr.map_or(1.0, |p| num(p, "metallicFactor", 1.0)),
                roughness: pbr.map_or(1.0, |p| num(p, "roughnessFactor", 1.0)),
                subsurface: m.get("extras").map_or(0.0, |e| num(e, "subsurface", 0.0)).clamp(0.0, 1.0),
                coat: m.get("extras").map_or(0.0, |e| num(e, "coat", 0.0)).clamp(0.0, 1.0),
                coat_roughness: m
                    .get("extras")
                    .map_or(crate::recipe::default_coat_roughness(), |e| {
                        num(e, "coatRoughness", crate::recipe::default_coat_roughness())
                    })
                    .clamp(0.02, 1.0),
                alpha_cutoff,
                double_sided: m.get("doubleSided").and_then(Value::as_bool).unwrap_or(false),
            });
        }

        // Meshes, through the nodes that place them.
        let meshes = arr(doc, "meshes");
        let mut morphs: Vec<String> = Vec::new();
        let mut joint_morphs: Vec<Vec<V3>> = Vec::new();
        let mut groom = None;
        let mut primitives = Vec::new();
        for (n, node) in nodes.iter().enumerate() {
            let Some(mesh) = idx(node, "mesh").and_then(|m| meshes.get(m)) else { continue };
            let names: Vec<String> = mesh
                .get("extras")
                .and_then(|e| e.get("targetNames"))
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            // The skin's joint list, mapped to ours.
            let skin_joints: Vec<usize> = match idx(node, "skin").and_then(|s| skins.get(s)) {
                Some(skin) => {
                    arr(skin, "joints").iter().map(|j| joint_of_node[&(j.as_u64().unwrap_or(0) as usize)]).collect()
                }
                None => Vec::new(),
            };
            // A mesh without a skin follows the nearest joint above its node (or the first joint).
            let rigid = {
                let mut up = parent[n];
                while let Some(p) = up {
                    if joint_of_node.contains_key(&p) {
                        break;
                    }
                    up = parent[p];
                }
                up.map_or(0, |p| joint_of_node[&p])
            };
            // With no joint at all (a static mesh: a scan), its vertices name joint 0 of none.
            // Skinned meshes are in bind space already (glTF ignores the node transform for them).
            let m = if skin_joints.is_empty() { worlds[n] } else { IDENTITY };
            if let Some(extras) = mesh.get("extras").and_then(|e| e.get("jointTargets")) {
                for name in &names {
                    if let Some(offsets) = extras.get(name).and_then(Value::as_array) {
                        let mut per_joint = vec![V3::ZERO; joints.len()];
                        for (sj, o) in offsets.iter().enumerate() {
                            let o: Vec<f32> = o
                                .as_array()
                                .map_or(vec![], |a| a.iter().filter_map(|x| x.as_f64().map(|f| f as f32)).collect());
                            if let (Some(&j), [x, y, z]) = (skin_joints.get(sj), o.as_slice()) {
                                per_joint[j] = V3::new(*x, *y, *z);
                            }
                        }
                        match morphs.iter().position(|m| m == name) {
                            Some(k) => joint_morphs[k] = per_joint,
                            None => {
                                morphs.push(name.clone());
                                joint_morphs.push(per_joint);
                            }
                        }
                    }
                }
            }
            for name in &names {
                if !morphs.contains(name) {
                    morphs.push(name.clone());
                    joint_morphs.push(vec![V3::ZERO; joints.len()]);
                }
            }
            if let Some(spec) = mesh.get("extras").and_then(|e| e.get("groom")) {
                if groom.is_some() {
                    return Err("two meshes carry a groom".into());
                }
                groom = Some(self.groom(spec, &skin_joints, materials.len()).map_err(|e| format!("mesh node {n}: groom: {e}"))?);
            }
            for (pi, p) in arr(mesh, "primitives").iter().enumerate() {
                let fail = |e: String| format!("mesh node {n}, primitive {pi}: {e}");
                if idx(p, "mode").unwrap_or(4) != 4 {
                    return Err(fail("only triangle lists are supported".into()));
                }
                let attrs = p.get("attributes").ok_or_else(|| fail("no attributes".into()))?;
                let pos = idx(attrs, "POSITION").ok_or_else(|| fail("no POSITION".into()))?;
                let positions: Vec<V3> =
                    self.read_v3(pos).map_err(fail)?.into_iter().map(|v| transform_point(&m, v)).collect();
                let count = positions.len();
                let normals = match idx(attrs, "NORMAL") {
                    Some(a) => Some(
                        self.read_v3(a)
                            .map_err(fail)?
                            .into_iter()
                            .map(|v| transform_vector(&m, v).normalize())
                            .collect(),
                    ),
                    None => None,
                };
                let uvs = match idx(attrs, "TEXCOORD_0") {
                    Some(a) => {
                        let (v, k) = self.read(a).map_err(fail)?;
                        if k != 2 {
                            return Err(fail("TEXCOORD_0 must be VEC2".into()));
                        }
                        v.as_chunks::<2>().0.iter().map(|c| [c[0], c[1]]).collect()
                    }
                    None => vec![[0.0; 2]; count],
                };
                let (pj, pw) = match (idx(attrs, "JOINTS_0"), idx(attrs, "WEIGHTS_0"), skin_joints.is_empty()) {
                    (Some(j), Some(w), false) => {
                        let (jv, jn) = self.read_raw_integers(j).map_err(fail)?;
                        let (wv, wn) = self.read(w).map_err(fail)?;
                        if jn != 4 || wn != 4 {
                            return Err(fail("JOINTS_0 / WEIGHTS_0 must be VEC4".into()));
                        }
                        let mut joints_out = Vec::with_capacity(count);
                        let mut weights_out = Vec::with_capacity(count);
                        for v in 0..count {
                            let mut js = [0u16; 4];
                            let mut ws = [0.0f32; 4];
                            for k in 0..4 {
                                let sj = jv[v * 4 + k] as usize;
                                ws[k] = wv[v * 4 + k].max(0.0);
                                js[k] = if ws[k] > 0.0 {
                                    *skin_joints.get(sj).ok_or_else(|| fail(format!("joint {sj} outside the skin")))?
                                        as u16
                                } else {
                                    0
                                };
                            }
                            let total: f32 = ws.iter().sum();
                            if total > 0.0 {
                                ws.iter_mut().for_each(|w| *w /= total);
                            } else {
                                ws = [1.0, 0.0, 0.0, 0.0];
                                js = [rigid as u16, 0, 0, 0];
                            }
                            joints_out.push(js);
                            weights_out.push(ws);
                        }
                        (joints_out, weights_out)
                    }
                    _ => (vec![[rigid as u16, 0, 0, 0]; count], vec![[1.0, 0.0, 0.0, 0.0]; count]),
                };
                let indices: Vec<u32> = match idx(p, "indices") {
                    Some(a) => self.read_raw_integers(a).map_err(fail)?.0.into_iter().collect(),
                    None => (0..count as u32).collect(),
                };
                if !indices.len().is_multiple_of(3) || indices.iter().any(|&i| i as usize >= count) {
                    return Err(fail("bad triangle indices".into()));
                }
                let mut prim_morphs = vec![Vec::new(); morphs.len()];
                for (t, target) in arr(p, "targets").iter().enumerate() {
                    let Some(a) = idx(target, "POSITION") else { continue };
                    let name = names.get(t).cloned().unwrap_or_else(|| format!("target{t}"));
                    let k = match morphs.iter().position(|m| *m == name) {
                        Some(k) => k,
                        None => {
                            morphs.push(name);
                            joint_morphs.push(vec![V3::ZERO; joints.len()]);
                            prim_morphs.push(Vec::new());
                            morphs.len() - 1
                        }
                    };
                    let deltas = self.read_v3(a).map_err(fail)?;
                    if deltas.len() != count {
                        return Err(fail(format!("target {t} has {} deltas for {count} vertices", deltas.len())));
                    }
                    prim_morphs[k] = deltas
                        .into_iter()
                        .enumerate()
                        .filter(|(_, d)| *d != V3::ZERO)
                        .map(|(i, d)| (i as u32, transform_vector(&m, d)))
                        .collect();
                }
                let material = match idx(p, "material") {
                    Some(mi) if mi < materials.len() => mi,
                    Some(mi) => return Err(fail(format!("material {mi} missing"))),
                    None => {
                        if !materials.iter().any(|m| m.name == "default") {
                            materials.push(MeshMaterial {
                                name: "default".into(),
                                base_color: [1.0; 4],
                                base_color_texture: None,
                                metallic_roughness_texture: None,
                                normal_texture: None,
                                occlusion_texture: None,
                                metallic: 0.0,
                                roughness: 1.0,
                                subsurface: 0.0,
                                coat: 0.0,
                                coat_roughness: crate::recipe::default_coat_roughness(),
                                alpha_cutoff: None,
                                double_sided: false,
                            });
                        }
                        materials.iter().position(|m| m.name == "default").unwrap()
                    }
                };
                primitives.push(Primitive {
                    material,
                    positions,
                    normals,
                    uvs,
                    joints: pj,
                    weights: pw,
                    indices,
                    morphs: prim_morphs,
                });
            }
        }
        for p in &mut primitives {
            p.morphs.resize(morphs.len(), Vec::new());
        }
        if primitives.is_empty() {
            return Err("no meshes".into());
        }
        let groups = meshes
            .iter()
            .find_map(|m| m.get("extras").and_then(|e| e.get("targetGroups")).and_then(Value::as_object))
            .map(|o| {
                o.iter()
                    .map(|(k, v)| {
                        let names = v
                            .as_array()
                            .map_or(Vec::new(), |a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect());
                        (k.clone(), names)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(MeshAsset { primitives, joints, materials, images, morphs, joint_morphs, groups, groom })
    }

    /// A mesh's groom (`extras.groom`, see [`MeshGroom`]); `skin_joints` maps its skin's joints to
    /// ours.
    fn groom(&self, spec: &Value, skin_joints: &[usize], materials: usize) -> Result<MeshGroom, String> {
        let material = idx(spec, "material").filter(|&m| m < materials).ok_or("no `material` of the asset's")?;
        let accessor = |key: &str| idx(spec, key).ok_or(format!("no `{key}` accessor"));
        let read = |key: &str, n: usize| -> Result<Vec<f32>, String> {
            let (v, k) = self.read(accessor(key)?)?;
            if k != n {
                return Err(format!("`{key}` has {k} components, not {n}"));
            }
            Ok(v)
        };
        let (counts, _) = self.read_raw_integers(accessor("counts")?)?;
        let points = self.read_v3(accessor("points")?)?;
        let (joints, jn) = self.read_raw_integers(accessor("joints")?)?;
        let locks = counts.len();
        let [normals, shape, spread, strands, root, tip, blend] =
            [("normals", 3), ("shape", 4), ("spread", 2), ("strands", 1), ("root", 3), ("tip", 3), ("blend", 2)]
                .map(|(key, n)| read(key, n));
        let (normals, shape, spread, strands) = (normals?, shape?, spread?, strands?);
        let (root, tip, blend) = (root?, tip?, blend?);
        let per_lock = [normals.len() / 3, shape.len() / 4, spread.len() / 2, strands.len(), root.len() / 3];
        if per_lock.iter().chain([tip.len() / 3, blend.len() / 2].iter()).any(|&n| n != locks) || jn != 2 {
            return Err(format!("its per-lock accessors do not all have {locks} elements"));
        }
        if counts.iter().map(|&c| c as usize).sum::<usize>() != points.len() {
            return Err("`counts` does not add up to the points".into());
        }
        let joint = |sj: u32| skin_joints.get(sj as usize).copied().ok_or(format!("joint {sj} outside the skin"));
        let mut out = Vec::with_capacity(locks);
        let mut at = 0;
        for l in 0..locks {
            let n = counts[l] as usize;
            if !(2..=MAX_LOCK_POINTS).contains(&n) {
                return Err(format!("lock {l} has {n} points (2 to {MAX_LOCK_POINTS})"));
            }
            let v3 = |a: &[f32]| [a[l * 3], a[l * 3 + 1], a[l * 3 + 2]];
            out.push(MeshLock {
                points: points[at..at + n].to_vec(),
                normal: V3::from(v3(&normals)).normalize(),
                width: shape[l * 4].max(0.0),
                taper: shape[l * 4 + 1].clamp(0.0, 1.0),
                clump: shape[l * 4 + 2].clamp(0.0, 1.0),
                wave: shape[l * 4 + 3].max(0.0),
                round: spread[l * 2].clamp(0.0, 1.0),
                stagger: spread[l * 2 + 1].clamp(0.0, 1.0),
                strands: strands[l].clamp(1.0, 400.0) as u16,
                root: v3(&root),
                tip: v3(&tip),
                joints: [joint(joints[l * 2])?, joint(joints[l * 2 + 1])?],
                blend: [blend[l * 2].clamp(0.0, 1.0), blend[l * 2 + 1].clamp(0.0, 1.0)],
            });
            at += n;
        }
        Ok(MeshGroom {
            material,
            width: num(spec, "width", 0.0005),
            detail: num(spec, "detail", crate::hair::HEAD_DETAIL).max(0.01),
            segment: num(spec, "segment", 0.02).max(0.002),
            locks: out,
        })
    }

    /// An integer accessor's values, not normalised (indices, joints).
    fn read_raw_integers(&self, index: usize) -> Result<(Vec<u32>, usize), String> {
        let a = arr(self.doc, "accessors").get(index).ok_or(format!("accessor {index} missing"))?;
        let count = idx(a, "count").ok_or("accessor without count")?;
        let n = match a.get("type").and_then(Value::as_str) {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC4") => 4,
            other => return Err(format!("integer accessor type {other:?} unsupported")),
        };
        let ctype = idx(a, "componentType").ok_or("accessor without componentType")?;
        if a.get("sparse").is_some() {
            return Err("sparse integer accessors are unsupported".into());
        }
        let view = idx(a, "bufferView").ok_or("integer accessor without bufferView")?;
        let (data, stride) = self.view(view)?;
        let mut out = vec![0.0f32; count * n];
        decode_components(data, idx(a, "byteOffset").unwrap_or(0), stride, ctype, false, count, n, &mut out)?;
        Ok((out.into_iter().map(|v| v as u32).collect(), n))
    }
}

fn component_size(ctype: usize) -> Result<usize, String> {
    Ok(match ctype {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        other => return Err(format!("component type {other} unsupported")),
    })
}

fn decode_integers(data: &[u8], offset: usize, ctype: usize, count: usize, out: &mut [f32]) -> Result<(), String> {
    decode_components(data, offset, 0, ctype, false, count, 1, out)
}

#[allow(clippy::too_many_arguments)]
fn decode_components(
    data: &[u8],
    offset: usize,
    stride: usize,
    ctype: usize,
    normalized: bool,
    count: usize,
    n: usize,
    out: &mut [f32],
) -> Result<(), String> {
    let size = component_size(ctype)?;
    let stride = if stride == 0 { size * n } else { stride };
    if count > 0 && offset + (count - 1) * stride + size * n > data.len() {
        return Err("accessor reaches past its bufferView".into());
    }
    for e in 0..count {
        for c in 0..n {
            let at = offset + e * stride + c * size;
            let b = &data[at..at + size];
            out[e * n + c] = match (ctype, normalized) {
                (5126, _) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                (5121, false) => b[0] as f32,
                (5121, true) => b[0] as f32 / 255.0,
                (5120, false) => b[0] as i8 as f32,
                (5120, true) => (b[0] as i8 as f32 / 127.0).max(-1.0),
                (5123, false) => u16::from_le_bytes([b[0], b[1]]) as f32,
                (5123, true) => u16::from_le_bytes([b[0], b[1]]) as f32 / 65535.0,
                (5122, false) => i16::from_le_bytes([b[0], b[1]]) as f32,
                (5122, true) => (i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0).max(-1.0),
                (5125, _) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
                _ => return Err(format!("component type {ctype} unsupported")),
            };
        }
    }
    Ok(())
}

/// Decode a PNG or JPEG into RGBA8.
pub fn decode_image(bytes: &[u8]) -> Result<Image, String> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(|e| format!("PNG: {e}"))?;
        let mut buf = vec![0; reader.output_buffer_size().ok_or("PNG: image too large")?];
        let info = reader.next_frame(&mut buf).map_err(|e| format!("PNG: {e}"))?;
        let (w, h) = (info.width, info.height);
        let px = (w * h) as usize;
        let rgba = match info.color_type {
            png::ColorType::Rgba => buf[..px * 4].to_vec(),
            png::ColorType::Rgb => {
                buf[..px * 3].as_chunks::<3>().0.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect()
            }
            png::ColorType::GrayscaleAlpha => {
                buf[..px * 2].as_chunks::<2>().0.iter().flat_map(|c| [c[0], c[0], c[0], c[1]]).collect()
            }
            png::ColorType::Grayscale => buf[..px].iter().flat_map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::Indexed => return Err("PNG: palette not expanded".into()),
        };
        Ok(Image { width: w, height: h, rgba })
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        let mut decoder = jpeg_decoder::Decoder::new(bytes);
        let pixels = decoder.decode().map_err(|e| format!("JPEG: {e}"))?;
        let info = decoder.info().ok_or("JPEG: no header")?;
        let rgba = match info.pixel_format {
            jpeg_decoder::PixelFormat::RGB24 => {
                pixels.as_chunks::<3>().0.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect()
            }
            jpeg_decoder::PixelFormat::L8 => pixels.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            other => return Err(format!("JPEG: pixel format {other:?} unsupported")),
        };
        Ok(Image { width: info.width as u32, height: info.height as u32, rgba })
    } else {
        Err("not a PNG or JPEG".into())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A `.glb` of one triangle, placed by `nodes`, whose joints are those of a skin of `joints`.
    fn triangle(nodes: Value, joints: &[usize]) -> Vec<u8> {
        let corners: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let mut bin: Vec<u8> = corners.iter().flat_map(|c| c.to_le_bytes()).collect();
        bin.extend([0u16, 1, 2, 0].iter().flat_map(|i| i.to_le_bytes()));
        let doc = json!({
            "nodes": nodes,
            "skins": [{ "joints": joints }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1 }] }],
            "bufferViews": [{ "buffer": 0, "byteLength": 36 }, { "buffer": 0, "byteOffset": 36, "byteLength": 8 }],
            "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
                          { "bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR" }]
        });
        let mut text = doc.to_string().into_bytes();
        text.resize(text.len().next_multiple_of(4), b' ');
        let mut out = b"glTF".to_vec();
        for word in [2, (28 + text.len() + bin.len()) as u32, text.len() as u32, 0x4E4F534A] {
            out.extend(word.to_le_bytes());
        }
        out.extend(&text);
        for word in [bin.len() as u32, 0x004E4942] {
            out.extend(word.to_le_bytes());
        }
        out.extend(&bin);
        out
    }

    /// Nodes that hold each other in a ring stand nowhere: the file is refused, whether or not the ring
    /// (or what is under it) is a skin's.
    #[test]
    fn a_node_that_is_its_own_ancestor_is_refused() {
        for (nodes, joints) in [
            (json!([{ "mesh": 0, "children": [1] }, { "children": [0] }]), vec![]),
            (json!([{ "children": [0] }, { "mesh": 0 }]), vec![0]),
            // Under a ring, not in it.
            (json!([{ "children": [1] }, { "children": [0, 2] }, { "mesh": 0 }]), vec![2]),
        ] {
            let refused = parse_glb(&triangle(nodes.clone(), &joints)).expect_err("a ring of nodes");
            assert!(refused.contains("is its own ancestor"), "{nodes}: {refused}");
        }
    }

    /// Every node above one moves it, however many there are: the last of a chain of 1,000, listed
    /// deepest first, each a millimetre above the one that holds it.
    #[test]
    fn a_deep_chain_of_nodes_moves_its_last_by_all_of_them() {
        let mut nodes = vec![json!({ "mesh": 0, "translation": [0, 0, 1] })];
        for held in 0..1000 {
            nodes.push(json!({ "name": format!("link {held}"), "translation": [0, 0.001, 0], "children": [held] }));
        }
        let read = parse_glb(&triangle(json!(nodes), &[1, 500])).unwrap();
        let first = read.primitives[0].positions[0];
        assert!((first - V3::new(0.0, 1.0, 1.0)).length() < 1e-4, "{first:?}");
        // The skin's two joints stand in it, the higher first and the lower's parent.
        let at: Vec<(Option<usize>, f32)> = read.joints.iter().map(|j| (j.parent, j.at.y)).collect();
        assert!(at[0].0.is_none() && at[1].0 == Some(0), "{at:?}");
        assert!((at[0].1 - 0.501).abs() < 1e-4 && (at[1].1 - 1.0).abs() < 1e-4, "{at:?}");
    }
}
