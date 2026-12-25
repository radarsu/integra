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

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};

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

impl MeshMaterial {
    /// White, rough and bare, called `name`: what a primitive that names no material has.
    pub fn plain(name: &str) -> MeshMaterial {
        MeshMaterial {
            name: name.into(),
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
        }
    }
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

    /// Which of its morphs is `name`, added (moving no joint) if there is none.
    fn ensure_morph(&mut self, name: &str) -> usize {
        self.morph(name).unwrap_or_else(|| {
            self.morphs.push(name.to_string());
            self.joint_morphs.push(vec![V3::ZERO; self.joints.len()]);
            self.morphs.len() - 1
        })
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
        let chunk = bytes[at + 8..].get(..len).ok_or("truncated chunk")?;
        match kind {
            0x4E4F534A => json = Some(chunk),
            0x004E4942 => bin = chunk,
            _ => {}
        }
        at += 8 + len.next_multiple_of(4);
    }
    let json = json.ok_or("no JSON chunk")?;
    let file: File = serde_json::from_slice(json).map_err(|e| format!("glTF JSON: {e}"))?;
    Doc { file: &file, bin }.asset()
}

// ---- the file's JSON ---------------------------------------------------------------------------
// Read straight into what is used of it. Its numbers are read as doubles and narrowed where they
// are used: a value halfway between two `f32`s (what quantising tools write) then rounds as it does
// for everyone who reads the file so.

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[derive(Default)]
struct File {
    nodes: Vec<Node>,
    skins: Vec<Skin>,
    meshes: Vec<Mesh>,
    materials: Vec<Material>,
    textures: Vec<Texture>,
    images: Vec<StoredImage>,
    accessors: Vec<Accessor>,
    buffer_views: Vec<View>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Node {
    name: Option<String>,
    children: Vec<usize>,
    matrix: Option<[f64; 16]>,
    translation: Option<[f64; 3]>,
    rotation: Option<[f64; 4]>,
    scale: Option<[f64; 3]>,
    mesh: Option<usize>,
    skin: Option<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Skin {
    joints: Vec<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Mesh {
    primitives: Vec<StoredPrimitive>,
    #[serde(deserialize_with = "ours")]
    extras: MeshExtras,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct MeshExtras {
    target_names: Vec<String>,
    joint_targets: HashMap<String, Vec<[f64; 3]>>,
    target_groups: BTreeMap<String, Vec<String>>,
    groom: Option<GroomSpec>,
}

#[derive(Deserialize)]
struct GroomSpec {
    material: usize,
    width: Option<f64>,
    detail: Option<f64>,
    segment: Option<f64>,
    counts: usize,
    points: usize,
    normals: usize,
    shape: usize,
    spread: usize,
    strands: usize,
    root: usize,
    tip: usize,
    joints: usize,
    blend: usize,
}

#[derive(Deserialize)]
struct StoredPrimitive {
    mode: Option<u32>,
    attributes: Attributes,
    indices: Option<usize>,
    material: Option<usize>,
    #[serde(default)]
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Attributes {
    #[serde(rename = "POSITION")]
    position: usize,
    #[serde(rename = "NORMAL")]
    normal: Option<usize>,
    #[serde(rename = "TEXCOORD_0")]
    uv: Option<usize>,
    #[serde(rename = "JOINTS_0")]
    joints: Option<usize>,
    #[serde(rename = "WEIGHTS_0")]
    weights: Option<usize>,
}

#[derive(Deserialize)]
struct Target {
    #[serde(rename = "POSITION")]
    position: Option<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Material {
    name: Option<String>,
    pbr_metallic_roughness: Pbr,
    normal_texture: Option<TextureRef>,
    occlusion_texture: Option<TextureRef>,
    alpha_mode: Option<String>,
    alpha_cutoff: Option<f64>,
    double_sided: bool,
    #[serde(deserialize_with = "ours")]
    extras: MaterialExtras,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Pbr {
    base_color_factor: Option<[f64; 4]>,
    base_color_texture: Option<TextureRef>,
    metallic_roughness_texture: Option<TextureRef>,
    metallic_factor: Option<f64>,
    roughness_factor: Option<f64>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct MaterialExtras {
    subsurface: f64,
    coat: f64,
    coat_roughness: Option<f64>,
}

#[derive(Deserialize)]
struct TextureRef {
    index: usize,
}

#[derive(Deserialize)]
struct Texture {
    source: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredImage {
    name: Option<String>,
    buffer_view: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accessor {
    buffer_view: Option<usize>,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
    #[serde(default)]
    normalized: bool,
    count: usize,
    #[serde(rename = "type")]
    kind: String,
    sparse: Option<Sparse>,
}

#[derive(Deserialize)]
struct Sparse {
    count: usize,
    indices: SparseIndices,
    values: SparseValues,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SparseIndices {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SparseValues {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct View {
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    #[serde(default)]
    byte_stride: usize,
}

/// `extras`, where any application may put any JSON: ours where it is an object, else nothing of ours.
fn ours<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(input: D) -> Result<T, D::Error> {
    struct Any<T>(PhantomData<T>);
    impl<'de, T: Default + Deserialize<'de>> Visitor<'de> for Any<T> {
        type Value = T;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("any JSON")
        }
        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
            T::deserialize(de::value::MapAccessDeserializer::new(map))
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<T, A::Error> {
            while seq.next_element::<de::IgnoredAny>()?.is_some() {}
            Ok(T::default())
        }
        fn visit_unit<E>(self) -> Result<T, E> {
            Ok(T::default())
        }
        fn visit_bool<E>(self, _: bool) -> Result<T, E> {
            Ok(T::default())
        }
        fn visit_i64<E>(self, _: i64) -> Result<T, E> {
            Ok(T::default())
        }
        fn visit_u64<E>(self, _: u64) -> Result<T, E> {
            Ok(T::default())
        }
        fn visit_f64<E>(self, _: f64) -> Result<T, E> {
            Ok(T::default())
        }
        fn visit_str<E>(self, _: &str) -> Result<T, E> {
            Ok(T::default())
        }
    }
    input.deserialize_any(Any(PhantomData))
}

// ---- the binary chunk --------------------------------------------------------------------------

/// Elements of the binary chunk: `count` of `N` numbers each, `stride` bytes apart from the start of
/// `data`, which holds all of them ([`Doc::elements`] saw to it).
#[derive(Clone, Copy)]
struct Elements<'a> {
    data: &'a [u8],
    stride: usize,
    count: usize,
    /// glTF's component type, and whether integers stand for 0..1 (or -1..1).
    kind: u32,
    normalized: bool,
}

fn component_size(kind: u32) -> Result<usize, String> {
    Ok(match kind {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        other => return Err(format!("component type {other} unsupported")),
    })
}

/// Refuses the kinds of component glTF gives no indices, joints and counts in.
fn unsigned(kind: u32) -> Result<(), String> {
    match kind {
        5121 | 5123 | 5125 => Ok(()),
        _ => Err(format!("component type {kind}, where unsigned integers are wanted")),
    }
}

impl<'a> Elements<'a> {
    /// Its elements, each the `N` components of `SIZE` bytes `one` reads.
    fn map<const SIZE: usize, const N: usize, T>(
        self,
        one: impl Fn([u8; SIZE]) -> T + Copy + 'a,
    ) -> impl ExactSizeIterator<Item = [T; N]> + 'a {
        (0..self.count).map(move |e| {
            let element = &self.data[e * self.stride..][..SIZE * N];
            std::array::from_fn(|c| one(std::array::from_fn(|b| element[c * SIZE + b])))
        })
    }

    /// Its elements as floats, normalised integers mapped to 0..1 or -1..1, handed to `take`.
    fn floats<const N: usize>(self, mut take: impl FnMut(usize, [f32; N])) {
        let mut all = |elements: &mut dyn Iterator<Item = [f32; N]>| elements.enumerate().for_each(|(i, v)| take(i, v));
        match (self.kind, self.normalized) {
            (5126, _) => self.map(f32::from_le_bytes).enumerate().for_each(|(i, v)| take(i, v)),
            (5125, _) => all(&mut self.map(|b| u32::from_le_bytes(b) as f32)),
            (5123, false) => all(&mut self.map(|b| u16::from_le_bytes(b) as f32)),
            (5123, true) => all(&mut self.map(|b| u16::from_le_bytes(b) as f32 / 65535.0)),
            (5122, false) => all(&mut self.map(|b| i16::from_le_bytes(b) as f32)),
            (5122, true) => all(&mut self.map(|b| (i16::from_le_bytes(b) as f32 / 32767.0).max(-1.0))),
            (5121, false) => all(&mut self.map(|b: [u8; 1]| b[0] as f32)),
            (5121, true) => all(&mut self.map(|b: [u8; 1]| b[0] as f32 / 255.0)),
            (_, false) => all(&mut self.map(|b: [u8; 1]| b[0] as i8 as f32)),
            (_, true) => all(&mut self.map(|b: [u8; 1]| (b[0] as i8 as f32 / 127.0).max(-1.0))),
        }
    }

    /// Its elements as the unsigned integers they are stored as (indices, joints, counts):
    /// [`unsigned`] kinds only.
    fn integers<const N: usize>(self) -> Vec<[u32; N]> {
        match self.kind {
            5125 => self.map(u32::from_le_bytes).collect(),
            5123 => self.map(|b| u16::from_le_bytes(b) as u32).collect(),
            _ => self.map(|b: [u8; 1]| b[0] as u32).collect(),
        }
    }
}

/// The most elements an accessor may say it has (a sparse one needs no bytes for them).
const MAX_ELEMENTS: usize = 1 << 24;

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

/// Doubles as the file has them, narrowed.
fn narrow<const N: usize>(v: [f64; N]) -> [f32; N] {
    v.map(|x| x as f32)
}

impl Node {
    /// Where it puts what it holds, in its parent.
    fn local(&self) -> Mat4 {
        if let Some(m) = self.matrix {
            return narrow(m);
        }
        let [x, y, z, w] = self.rotation.map_or([0.0, 0.0, 0.0, 1.0], narrow);
        let s = self.scale.map_or([1.0; 3], narrow);
        let t = self.translation.map_or([0.0; 3], narrow);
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
}

/// The file's nodes as a tree: each one's parent, how it stands in the scene, and which of the skins'
/// joints it is.
struct Tree {
    world: Vec<Mat4>,
    joint: Vec<Option<usize>>,
    /// The joint nearest above each.
    above: Vec<Option<usize>>,
    joints: Vec<Joint>,
}

impl File {
    fn tree(&self) -> Result<Tree, String> {
        let n = self.nodes.len();
        let mut parent = vec![None; n];
        for (i, node) in self.nodes.iter().enumerate() {
            for &c in node.children.iter().filter(|&&c| c < n) {
                parent[c] = Some(i);
            }
        }
        // Parents before children, by how many nodes stand above each: walked up to the first node whose
        // number is known, so a chain of thousands costs each of them one step.
        const UNKNOWN: usize = usize::MAX;
        let mut depth = vec![UNKNOWN; n];
        for i in 0..n {
            let (mut steps, mut up) = (0, Some(i));
            while let Some(p) = up.filter(|&p| depth[p] == UNKNOWN) {
                if steps == n {
                    return Err(format!("node {i} is its own ancestor"));
                }
                steps += 1;
                up = parent[p];
            }
            let known = up.map_or(0, |p| depth[p] + 1);
            let mut at = i;
            for step in (0..steps).rev() {
                depth[at] = known + step;
                at = parent[at].unwrap_or(at);
            }
        }
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|&i| depth[i]);
        // Joints: every node any skin names.
        let mut is_joint = vec![false; n];
        for &j in self.skins.iter().flat_map(|skin| &skin.joints) {
            *is_joint.get_mut(j).ok_or_else(|| format!("skin joint {j} is not a node"))? = true;
        }
        let world = self.nodes.iter().map(Node::local).collect();
        let mut tree = Tree { world, joint: vec![None; n], above: vec![None; n], joints: Vec::new() };
        let mut names = HashSet::new();
        for i in order {
            if let Some(p) = parent[i] {
                tree.world[i] = mat_mul(&tree.world[p], &tree.world[i]);
                tree.above[i] = tree.joint[p].or(tree.above[p]);
            }
            if !is_joint[i] {
                continue;
            }
            let name = self.nodes[i].name.clone().unwrap_or_else(|| format!("joint{i}"));
            if !names.insert(name.clone()) {
                return Err(format!("two joints are named `{name}`"));
            }
            let at = V3::new(tree.world[i][12], tree.world[i][13], tree.world[i][14]);
            tree.joint[i] = Some(tree.joints.len());
            tree.joints.push(Joint { name, parent: tree.above[i], at });
        }
        // A vertex names its joints in 16 bits.
        if tree.joints.len() > u16::MAX as usize {
            return Err(format!("{} joints (at most {})", tree.joints.len(), u16::MAX));
        }
        Ok(tree)
    }

    fn image_of(&self, texture: &Option<TextureRef>) -> Option<usize> {
        self.textures.get(texture.as_ref()?.index)?.source.filter(|&s| s < self.images.len())
    }

    fn material(&self, index: usize) -> MeshMaterial {
        let m = &self.materials[index];
        let pbr = &m.pbr_metallic_roughness;
        MeshMaterial {
            name: m.name.clone().unwrap_or_else(|| format!("material{index}")),
            base_color: pbr.base_color_factor.map_or([1.0; 4], narrow),
            base_color_texture: self.image_of(&pbr.base_color_texture),
            metallic_roughness_texture: self.image_of(&pbr.metallic_roughness_texture),
            normal_texture: self.image_of(&m.normal_texture),
            occlusion_texture: self.image_of(&m.occlusion_texture),
            metallic: pbr.metallic_factor.unwrap_or(1.0) as f32,
            roughness: pbr.roughness_factor.unwrap_or(1.0) as f32,
            subsurface: (m.extras.subsurface as f32).clamp(0.0, 1.0),
            coat: (m.extras.coat as f32).clamp(0.0, 1.0),
            coat_roughness: m
                .extras
                .coat_roughness
                .map_or_else(crate::recipe::default_coat_roughness, |r| (r as f32).clamp(0.02, 1.0)),
            alpha_cutoff: match m.alpha_mode.as_deref() {
                Some("MASK") => Some(m.alpha_cutoff.unwrap_or(0.5) as f32),
                Some("BLEND") => Some(0.5),
                _ => None,
            },
            double_sided: m.double_sided,
        }
    }
}

struct Doc<'a> {
    file: &'a File,
    bin: &'a [u8],
}

impl<'a> Doc<'a> {
    fn view(&self, index: usize) -> Result<&'a [u8], String> {
        let view = self.file.buffer_views.get(index).ok_or(format!("bufferView {index} missing"))?;
        if view.buffer != 0 {
            return Err("only the binary chunk's buffer (0) is supported".into());
        }
        self.bin
            .get(view.byte_offset..)
            .and_then(|from| from.get(..view.byte_length))
            .ok_or(format!("bufferView {index} outside the buffer"))
    }

    /// `count` elements of `components` numbers each, `offset` bytes into view `view`.
    #[allow(clippy::too_many_arguments)]
    fn elements(
        &self,
        view: usize,
        offset: usize,
        stride: usize,
        kind: u32,
        normalized: bool,
        count: usize,
        components: usize,
    ) -> Result<Elements<'a>, String> {
        let size = component_size(kind)? * components;
        let stride = if stride == 0 { size } else { stride };
        let data = self.view(view)?;
        if count == 0 {
            return Ok(Elements { data: &[], stride, count, kind, normalized });
        }
        let data = data.get(offset..).unwrap_or(&[]);
        if data.len() < size || count - 1 > (data.len() - size) / stride {
            return Err("accessor reaches past its bufferView".into());
        }
        Ok(Elements { data, stride, count, kind, normalized })
    }

    fn accessor(&self, index: usize, components: usize) -> Result<&'a Accessor, String> {
        let a = self.file.accessors.get(index).ok_or(format!("accessor {index} missing"))?;
        let has = match a.kind.as_str() {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            other => return Err(format!("accessor {index}: type {other} unsupported")),
        };
        if a.count > MAX_ELEMENTS {
            return Err(format!("accessor {index} has {} elements (at most {MAX_ELEMENTS})", a.count));
        }
        if has != components {
            return Err(format!("accessor {index} has {has} components, not {components}"));
        }
        Ok(a)
    }

    fn stride(&self, view: usize) -> usize {
        self.file.buffer_views.get(view).map_or(0, |v| v.byte_stride)
    }

    /// Accessor `index`'s elements, each `one` of its `N` numbers (normalised integers mapped to 0..1
    /// or -1..1).
    fn floats<const N: usize, T: Clone>(&self, index: usize, one: impl Fn([f32; N]) -> T) -> Result<Vec<T>, String> {
        self.all(self.accessor(index, N)?, one)
    }

    /// Accessor `a`'s elements, each `one` of its `N` numbers.
    fn all<const N: usize, T: Clone>(&self, a: &Accessor, one: impl Fn([f32; N]) -> T) -> Result<Vec<T>, String> {
        let mut out = Vec::new();
        match a.buffer_view {
            Some(view) => {
                let all =
                    self.elements(view, a.byte_offset, self.stride(view), a.component_type, a.normalized, a.count, N)?;
                out.reserve_exact(a.count);
                all.floats(|_, v| out.push(one(v)));
            }
            None => out.resize(a.count, one([0.0; N])),
        }
        self.replaced(a, |i, v| out[i] = one(v))?;
        Ok(out)
    }

    /// The elements a sparse accessor has other numbers for, each once and in order, handed to `take`.
    fn replaced<const N: usize>(&self, a: &Accessor, mut take: impl FnMut(usize, [f32; N])) -> Result<(), String> {
        let Some(s) = &a.sparse else { return Ok(()) };
        unsigned(s.indices.component_type)?;
        let (at, by) = (&s.indices, &s.values);
        let which =
            self.elements(at.buffer_view, at.byte_offset, 0, at.component_type, false, s.count, 1)?.integers::<1>();
        if which.last().is_some_and(|&[i]| i as usize >= a.count) || !which.is_sorted_by(|a, b| a < b) {
            return Err("sparse indices that do not increase, or reach past their accessor".into());
        }
        self.elements(by.buffer_view, by.byte_offset, 0, a.component_type, a.normalized, s.count, N)?
            .floats(|k, v| take(which[k][0] as usize, v));
        Ok(())
    }

    /// Whom the morph target of accessor `a` moves, turned by `place`: the vertices it holds more than
    /// zeros for. A sparse one names them (a face's target a few hundred of its thousands).
    fn moved(&self, a: &Accessor, place: &Mat4) -> Result<Vec<(u32, V3)>, String> {
        let mut moved = Vec::new();
        let mut take = |i: usize, by: [f32; 3]| {
            let by = V3::from(by);
            if by != V3::ZERO {
                moved.push((i as u32, transform_vector(place, by)));
            }
        };
        match a.buffer_view {
            None => self.replaced(a, take)?,
            Some(_) => self.all(a, |v| v)?.into_iter().enumerate().for_each(|(i, by)| take(i, by)),
        }
        Ok(moved)
    }

    fn points(&self, index: usize) -> Result<Vec<V3>, String> {
        self.floats(index, V3::from)
    }

    /// An accessor of integers (indices, joints, counts).
    fn integers<const N: usize>(&self, index: usize) -> Result<Vec<[u32; N]>, String> {
        let a = self.accessor(index, N)?;
        if a.sparse.is_some() {
            return Err("sparse integer accessors are unsupported".into());
        }
        unsigned(a.component_type)?;
        let view = a.buffer_view.ok_or("integer accessor without bufferView")?;
        Ok(self.elements(view, a.byte_offset, self.stride(view), a.component_type, false, a.count, N)?.integers())
    }

    fn asset(&self) -> Result<MeshAsset, String> {
        let file = self.file;
        let tree = file.tree()?;
        let mut asset = MeshAsset {
            primitives: Vec::new(),
            joints: tree.joints.clone(),
            materials: (0..file.materials.len()).map(|i| file.material(i)).collect(),
            images: Vec::new(),
            morphs: Vec::new(),
            joint_morphs: Vec::new(),
            groups: Vec::new(),
            groom: None,
        };
        for (i, image) in file.images.iter().enumerate() {
            let view = image
                .buffer_view
                .ok_or(format!("image {i}: only images embedded in the .glb are supported (no external URIs)"))?;
            let name = image.name.clone().unwrap_or_else(|| format!("image{i}"));
            asset.images.push(EncodedImage { name, bytes: self.view(view)?.to_vec() });
        }
        // Meshes, through the nodes that place them.
        for (n, node) in file.nodes.iter().enumerate() {
            let Some(mesh) = node.mesh.and_then(|m| file.meshes.get(m)) else { continue };
            // The skin's joint list, mapped to ours.
            let skin: Vec<usize> = node
                .skin
                .and_then(|s| file.skins.get(s))
                .map_or(Vec::new(), |skin| skin.joints.iter().filter_map(|&j| tree.joint[j]).collect());
            let extras = &mesh.extras;
            for name in &extras.target_names {
                let Some(offsets) = extras.joint_targets.get(name) else { continue };
                let k = asset.ensure_morph(name);
                asset.joint_morphs[k].fill(V3::ZERO);
                for (&j, by) in skin.iter().zip(offsets) {
                    asset.joint_morphs[k][j] = V3::from(narrow(*by));
                }
            }
            for name in &extras.target_names {
                asset.ensure_morph(name);
            }
            if let Some(spec) = &extras.groom {
                if asset.groom.is_some() {
                    return Err("two meshes carry a groom".into());
                }
                asset.groom = Some(self.groom(spec, &skin).map_err(|e| format!("mesh node {n}: groom: {e}"))?);
            }
            // A mesh without a skin follows the nearest joint above its node, or the first joint (with
            // none at all, a scan, its vertices name joint 0 of none), and stands where its node does.
            // Skinned meshes are in bind space already (glTF ignores the node transform for them).
            let place = if skin.is_empty() { tree.world[n] } else { IDENTITY };
            let rigid = tree.above[n].unwrap_or(0) as u16;
            for (pi, p) in mesh.primitives.iter().enumerate() {
                self.primitive(p, &extras.target_names, &skin, rigid, &place, &mut asset)
                    .map_err(|e| format!("mesh node {n}, primitive {pi}: {e}"))?;
            }
        }
        for p in &mut asset.primitives {
            p.morphs.resize(asset.morphs.len(), Vec::new());
        }
        if asset.primitives.is_empty() {
            return Err("no meshes".into());
        }
        if let Some(mesh) = file.meshes.iter().find(|m| !m.extras.target_groups.is_empty()) {
            asset.groups = mesh.extras.target_groups.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        }
        Ok(asset)
    }

    /// Primitive `p`, of a mesh whose morph targets are `targets`: bound to `skin`'s joints or else to
    /// `rigid`, standing at `place`.
    fn primitive(
        &self,
        p: &StoredPrimitive,
        targets: &[String],
        skin: &[usize],
        rigid: u16,
        place: &Mat4,
        asset: &mut MeshAsset,
    ) -> Result<(), String> {
        if p.mode.is_some_and(|mode| mode != 4) {
            return Err("only triangle lists are supported".into());
        }
        let positions = self.floats(p.attributes.position, |v| transform_point(place, V3::from(v)))?;
        let count = positions.len();
        let per_vertex = |what: &str, has: usize| {
            if has == count { Ok(()) } else { Err(format!("{has} {what} for {count} vertices")) }
        };
        let normals = match p.attributes.normal {
            Some(a) => {
                let read = self.floats(a, |v| transform_vector(place, V3::from(v)).normalize())?;
                per_vertex("normals", read.len())?;
                Some(read)
            }
            None => None,
        };
        let uvs = match p.attributes.uv {
            Some(a) => self.floats(a, |v: [f32; 2]| v)?,
            None => vec![[0.0; 2]; count],
        };
        per_vertex("TEXCOORD_0", uvs.len())?;
        let mut joints = vec![[rigid, 0, 0, 0]; count];
        let mut weights = vec![[1.0, 0.0, 0.0, 0.0]; count];
        if let (Some(j), Some(w), false) = (p.attributes.joints, p.attributes.weights, skin.is_empty()) {
            let bound = self.integers::<4>(j)?;
            let held = self.floats(w, |v: [f32; 4]| v.map(|w| w.max(0.0)))?;
            per_vertex("JOINTS_0", bound.len())?;
            per_vertex("WEIGHTS_0", held.len())?;
            for (((js, ws), bound), held) in joints.iter_mut().zip(&mut weights).zip(bound).zip(held) {
                let total: f32 = held.iter().sum();
                if total <= 0.0 {
                    continue;
                }
                for k in 0..4 {
                    ws[k] = held[k] / total;
                    js[k] = if held[k] > 0.0 {
                        let j = bound[k] as usize;
                        *skin.get(j).ok_or_else(|| format!("joint {j} outside the skin"))? as u16
                    } else {
                        0
                    };
                }
            }
        }
        let indices: Vec<u32> = match p.indices {
            Some(a) => self.integers::<1>(a)?.into_iter().map(|[i]| i).collect(),
            None => (0..count as u32).collect(),
        };
        if !indices.len().is_multiple_of(3) || indices.iter().any(|&i| i as usize >= count) {
            return Err("bad triangle indices".into());
        }
        let mut morphs = vec![Vec::new(); asset.morphs.len()];
        for (t, target) in p.targets.iter().enumerate() {
            let Some(a) = target.position else { continue };
            let k = match targets.get(t) {
                Some(name) => asset.ensure_morph(name),
                None => asset.ensure_morph(&format!("target{t}")),
            };
            if morphs.len() <= k {
                morphs.resize(k + 1, Vec::new());
            }
            let by = self.accessor(a, 3)?;
            if by.count != count {
                return Err(format!("target {t} has {} deltas for {count} vertices", by.count));
            }
            morphs[k] = self.moved(by, place)?;
        }
        let material = match p.material {
            Some(m) if m < self.file.materials.len() => m,
            Some(m) => return Err(format!("material {m} missing")),
            None => asset.material("default").unwrap_or_else(|| {
                asset.materials.push(MeshMaterial::plain("default"));
                asset.materials.len() - 1
            }),
        };
        asset.primitives.push(Primitive { material, positions, normals, uvs, joints, weights, indices, morphs });
        Ok(())
    }

    /// A mesh's coat (`extras.groom`, see [`MeshGroom`]); `skin` maps its skin's joints to ours.
    fn groom(&self, spec: &GroomSpec, skin: &[usize]) -> Result<MeshGroom, String> {
        if spec.material >= self.file.materials.len() {
            return Err("no `material` of the asset's".into());
        }
        let counts = self.integers::<1>(spec.counts)?;
        let pairs = self.integers::<2>(spec.joints)?;
        let points = self.points(spec.points)?;
        let normals = self.floats(spec.normals, |v| V3::from(v).normalize())?;
        let shape = self.floats(spec.shape, |v: [f32; 4]| v)?;
        let spread = self.floats(spec.spread, |v: [f32; 2]| v)?;
        let strands = self.floats(spec.strands, |[n]: [f32; 1]| n)?;
        let root = self.floats(spec.root, |v: [f32; 3]| v)?;
        let tip = self.floats(spec.tip, |v: [f32; 3]| v)?;
        let blend = self.floats(spec.blend, |v: [f32; 2]| v)?;
        let n = counts.len();
        let per_lock =
            [pairs.len(), normals.len(), shape.len(), spread.len(), strands.len(), root.len(), tip.len(), blend.len()];
        if per_lock.iter().any(|&k| k != n) {
            return Err(format!("its per-lock accessors do not all have {n} elements"));
        }
        let joint = |sj: u32| skin.get(sj as usize).copied().ok_or(format!("joint {sj} outside the skin"));
        let mut locks = Vec::with_capacity(n);
        let mut rest = &points[..];
        for l in 0..n {
            let count = counts[l][0] as usize;
            if !(2..=MAX_LOCK_POINTS).contains(&count) {
                return Err(format!("lock {l} has {count} points (2 to {MAX_LOCK_POINTS})"));
            }
            let (own, after) = rest.split_at_checked(count).ok_or("`counts` does not add up to the points")?;
            rest = after;
            let ([width, taper, clump, wave], [round, stagger]) = (shape[l], spread[l]);
            locks.push(MeshLock {
                points: own.to_vec(),
                normal: normals[l],
                width: width.max(0.0),
                taper: taper.clamp(0.0, 1.0),
                clump: clump.clamp(0.0, 1.0),
                wave: wave.max(0.0),
                round: round.clamp(0.0, 1.0),
                stagger: stagger.clamp(0.0, 1.0),
                strands: strands[l].clamp(1.0, 400.0) as u16,
                root: root[l],
                tip: tip[l],
                joints: [joint(pairs[l][0])?, joint(pairs[l][1])?],
                blend: blend[l].map(|b| b.clamp(0.0, 1.0)),
            });
        }
        if !rest.is_empty() {
            return Err("`counts` does not add up to the points".into());
        }
        Ok(MeshGroom {
            material: spec.material,
            width: spec.width.unwrap_or(0.0005) as f32,
            detail: spec.detail.map_or(crate::hair::HEAD_DETAIL, |d| d as f32).max(0.01),
            segment: (spec.segment.unwrap_or(0.02) as f32).max(0.002),
            locks,
        })
    }
}

/// The most bytes a byte of deflate stands for: 258 for two bits.
const MOST_INFLATED: usize = 1032;
/// The most pixels a byte of a JPEG stands for: a block of 64 for each bit.
const MOST_BLOCKS: usize = 512;

/// Decode a PNG or JPEG into RGBA8. One that says it is larger than its bytes can hold is refused
/// before memory is taken for it.
pub fn decode_image(bytes: &[u8]) -> Result<Image, String> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(|e| format!("PNG: {e}"))?;
        let size = reader.output_buffer_size().ok_or("PNG: image too large")?;
        if reader.info().raw_bytes() / MOST_INFLATED > bytes.len() {
            return Err("PNG: too few rows".into());
        }
        let mut buf = vec![0; size];
        let info = reader.next_frame(&mut buf).map_err(|e| format!("PNG: {e}"))?;
        let (w, h) = (info.width, info.height);
        let px = w as usize * h as usize;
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
        decoder.read_info().map_err(|e| format!("JPEG: {e}"))?;
        let info = decoder.info().ok_or("JPEG: no header")?;
        if info.width as usize * info.height as usize / MOST_BLOCKS > bytes.len() {
            return Err("JPEG: too few blocks".into());
        }
        let pixels = decoder.decode().map_err(|e| format!("JPEG: {e}"))?;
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
    use serde_json::{Value, json};

    use super::*;

    /// A `.glb` of `doc` and the binary chunk `bin`.
    fn glb(doc: &Value, bin: &[u8]) -> Vec<u8> {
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
        out.extend(bin);
        out
    }

    /// Everything the parser reads, in one mesh: two vertices short of a quad, skinned, morphed, coated,
    /// its numbers in several component types, one accessor sparse and one with no bytes at all.
    fn everything() -> (Value, Vec<u8>) {
        let mut bin: Vec<u8> = Vec::new();
        let (mut views, mut accessors) = (Vec::new(), Vec::new());
        let mut add = |bytes: Vec<u8>, component: u32, kind: &str, count: usize, normalized: bool| {
            views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() }));
            bin.extend(&bytes);
            bin.resize(bin.len().next_multiple_of(4), 0);
            accessors.push(json!({ "bufferView": views.len() - 1, "componentType": component, "count": count,
                                   "type": kind, "normalized": normalized }));
            accessors.len() - 1
        };
        let f32s = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let u16s = |v: &[u16]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let position = add(f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0]), 5126, "VEC3", 4, false);
        let normal = add([[0u8, 0, 127]; 4].concat(), 5120, "VEC3", 4, true);
        let uv = add(u16s(&[0, 0, 65535, 0, 0, 65535, 65535, 65535]), 5123, "VEC2", 4, true);
        let joints = add(vec![0, 1, 0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0], 5121, "VEC4", 4, false);
        let weights = add([[200u8, 55, 0, 0]; 4].concat(), 5121, "VEC4", 4, true);
        let indices =
            add([0u32, 1, 2, 2, 1, 3].iter().flat_map(|i| i.to_le_bytes()).collect(), 5125, "SCALAR", 6, false);
        let which = add(u16s(&[1, 3]), 5123, "SCALAR", 2, false);
        let by = add(f32s(&[0.0, 0.0, 0.5, 0.0, 0.0, -0.5]), 5126, "VEC3", 2, false);
        let counts = add(vec![2], 5121, "SCALAR", 1, false);
        let points = add(f32s(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.1]), 5126, "VEC3", 2, false);
        let ones3 = add(f32s(&[0.0, 0.0, 1.0]), 5126, "VEC3", 1, false);
        let ones4 = add(f32s(&[0.01, 0.5, 0.5, 0.01]), 5126, "VEC4", 1, false);
        let ones2 = add(f32s(&[0.5, 0.5]), 5126, "VEC2", 1, false);
        let strands = add(vec![9], 5121, "SCALAR", 1, false);
        let pair = add(vec![0, 1], 5121, "VEC2", 1, false);
        let image = add(vec![0xFF, 0xD8, 0xFF], 5121, "SCALAR", 3, false);
        // A morph moving two of the four, and one its file gives no bytes: it moves nothing.
        accessors.push(json!({ "componentType": 5126, "count": 4, "type": "VEC3",
            "sparse": { "count": 2, "indices": { "bufferView": which, "componentType": 5123 }, "values": { "bufferView": by } } }));
        let sparse = accessors.len() - 1;
        accessors.push(json!({ "componentType": 5126, "count": 4, "type": "VEC3" }));
        let still = accessors.len() - 1;
        let doc = json!({
            "nodes": [{ "name": "hips", "children": [1], "translation": [0, 1, 0], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1] },
                      { "name": "chest", "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0.5, 0, 1] },
                      { "mesh": 0, "skin": 0 }],
            "skins": [{ "joints": [0, 1] }],
            "images": [{ "name": "skin", "bufferView": image }],
            "textures": [{ "source": 0 }],
            "materials": [{ "name": "skin", "alphaMode": "MASK", "alphaCutoff": 0.3, "doubleSided": true,
                            "pbrMetallicRoughness": { "baseColorFactor": [1, 0.5, 0.25, 1], "baseColorTexture": { "index": 0 },
                                                      "metallicFactor": 0.1, "roughnessFactor": 0.7 },
                            "normalTexture": { "index": 0 }, "extras": { "subsurface": 0.5, "coat": 0.2, "coatRoughness": 0.4 } }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": position, "NORMAL": normal, "TEXCOORD_0": uv,
                                                          "JOINTS_0": joints, "WEIGHTS_0": weights },
                                          "indices": indices, "material": 0, "targets": [{ "POSITION": sparse }, { "POSITION": still }] }],
                         "extras": { "targetNames": ["tall", "still"], "jointTargets": { "tall": [[0, 0.1, 0], [0, 0.2, 0]] },
                                     "targetGroups": { "body": ["tall"] },
                                     "groom": { "material": 0, "width": 0.001, "counts": counts, "points": points,
                                                "normals": ones3, "shape": ones4, "spread": ones2, "strands": strands,
                                                "root": ones3, "tip": ones3, "joints": pair, "blend": ones2 } } }],
            "bufferViews": views, "accessors": accessors
        });
        (doc, bin)
    }

    #[test]
    fn everything_a_file_may_hold_is_read() {
        let (doc, bin) = everything();
        let read = parse_glb(&glb(&doc, &bin)).unwrap();
        let p = &read.primitives[0];
        assert_eq!(p.positions[3], V3::new(1.0, 1.0, 0.0));
        assert_eq!(p.normals.as_ref().unwrap()[2], V3::Z);
        assert_eq!(p.uvs, [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]);
        assert_eq!(p.joints[1], [1, 0, 0, 0]);
        assert!((p.weights[0][0] - 200.0 / 255.0).abs() < 1e-6 && p.weights[0][2] == 0.0, "{:?}", p.weights[0]);
        assert_eq!(p.indices, [0, 1, 2, 2, 1, 3]);
        assert_eq!(read.morphs, ["tall", "still"]);
        assert_eq!(p.morphs, [vec![(1, V3::Z * 0.5), (3, V3::Z * -0.5)], vec![]]);
        assert_eq!(read.joint_positions(&[1.0, 1.0]), [V3::Y * 1.1, V3::Y * 1.7]);
        let groom = read.groom.unwrap();
        assert_eq!((groom.locks[0].strands, groom.locks[0].joints), (9, [0, 1]));
        assert_eq!(read.groups, [("body".to_string(), vec!["tall".to_string()])]);
        let skin = &read.materials[0];
        assert_eq!((skin.base_color_texture, skin.alpha_cutoff, skin.coat_roughness), (Some(0), Some(0.3), 0.4));
        assert_eq!(read.images[0].bytes, [0xFF, 0xD8, 0xFF]);
    }

    /// `extras` may be any JSON (the specification's words): what is not ours is passed over.
    #[test]
    fn extras_of_any_kind_are_passed_over() {
        let (doc, bin) = everything();
        for other in [
            json!(null),
            json!(true),
            json!(-7),
            json!(1.5),
            json!("made by hand"),
            json!([1, { "coat": 2 }]),
            json!({ "id": 7 }),
        ] {
            let mut doc = doc.clone();
            doc["materials"][0]["extras"] = other.clone();
            doc["meshes"][0]["extras"] = other.clone();
            let read = parse_glb(&glb(&doc, &bin)).unwrap_or_else(|e| panic!("{other}: {e}"));
            assert_eq!((read.materials[0].coat, read.groom.is_none()), (0.0, true), "{other}");
            assert_eq!(read.morphs, ["target0", "target1"]);
        }
    }

    /// An index is a whole number to its last bit, past what a float holds.
    #[test]
    fn indices_past_two_to_the_24th_are_read_exactly() {
        let bytes: Vec<u8> = [16_777_217u32, u32::MAX].iter().flat_map(|i| i.to_le_bytes()).collect();
        let all = Elements { data: &bytes, stride: 4, count: 2, kind: 5125, normalized: false };
        assert_eq!(all.integers::<1>(), [[16_777_217], [u32::MAX]]);
    }

    /// Accessors that disagree about how many vertices there are, say they hold more than any file
    /// could, or point past their bytes are refused, whatever they are of.
    #[test]
    fn accessors_that_lie_are_refused() {
        let (doc, bin) = everything();
        let accessors = doc["accessors"].as_array().unwrap().len();
        for a in 0..accessors {
            // (The sparse accessor's own two and the image's: read as views, not by these.)
            if [6, 7, 15].contains(&a) {
                continue;
            }
            for count in [json!(3), json!(5), json!(1u64 << 40), json!(u64::MAX)] {
                if doc["accessors"][a]["count"] == count {
                    continue;
                }
                let mut doc = doc.clone();
                doc["accessors"][a]["count"] = count.clone();
                assert!(parse_glb(&glb(&doc, &bin)).is_err() || (a == 5 && count == json!(3)), "accessor {a}: {count}");
            }
        }
        for v in 0..doc["bufferViews"].as_array().unwrap().len() {
            for (key, value) in [
                ("byteOffset", u64::MAX),
                ("byteLength", u64::MAX),
                ("byteStride", u64::MAX),
                ("byteOffset", bin.len() as u64),
            ] {
                let mut doc = doc.clone();
                doc["bufferViews"][v][key] = json!(value);
                let refused = parse_glb(&glb(&doc, &bin)).is_err();
                // One element, or none but its first, needs no stride; an image's view has none.
                assert!(refused || key == "byteStride", "view {v}: {key} {value}");
            }
        }
    }

    /// A picture that says it is larger than its bytes can hold is refused before memory is taken for it.
    #[test]
    fn a_picture_larger_than_its_bytes_is_refused() {
        let claims = |mut bytes: Vec<u8>, at: usize, side: &[u8]| {
            assert!(decode_image(&bytes).is_ok());
            bytes[at..at + side.len()].copy_from_slice(side);
            bytes[at + side.len()..at + 2 * side.len()].copy_from_slice(side);
            decode_image(&bytes).map(|i| (i.width, i.height))
        };
        let mut photo = Vec::new();
        jpeg_encoder::Encoder::new(&mut photo, 90).encode(&[90; 48], 4, 4, jpeg_encoder::ColorType::Rgb).unwrap();
        let frame = photo.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap() + 5;
        assert_eq!(claims(photo, frame, &8192u16.to_be_bytes()), Err("JPEG: too few blocks".into()));

        let mut drawn = Vec::new();
        let mut encoder = png::Encoder::new(&mut drawn, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header().unwrap().write_image_data(&[1, 2, 3, 4]).unwrap();
        for side in [9_000, 90_000, 1 << 30] {
            // (Its checksum with it, or it is refused for that.)
            let mut crc = u32::MAX;
            let head = [&b"IHDR"[..], &u32::to_be_bytes(side), &u32::to_be_bytes(side), &drawn[24..29]].concat();
            for b in &head {
                crc = (0..8).fold(crc ^ *b as u32, |c, _| (c >> 1) ^ if c & 1 == 1 { 0xEDB8_8320 } else { 0 });
            }
            let mut bytes = drawn.clone();
            bytes[12..29].copy_from_slice(&head);
            bytes[29..33].copy_from_slice(&(!crc).to_be_bytes());
            let said = decode_image(&bytes).map(|i| i.width).unwrap_err();
            assert!(["PNG: too few rows", "PNG: limits are exceeded"].contains(&&*said), "{side}: {said}");
        }
    }

    /// A file damaged anywhere is refused or read, and never a panic or gigabytes of memory.
    #[test]
    fn a_damaged_file_never_panics() {
        let (doc, bin) = everything();
        let whole = glb(&doc, &bin);
        for end in 0..whole.len() {
            assert!(parse_glb(&whole[..end]).is_err(), "cut at {end}");
        }
        let mut rng = integra_math::random::Rng::seeded(7);
        let mut read = 0;
        for _ in 0..30_000 {
            let mut bytes = whole.clone();
            for _ in 0..1 + rng.below(4) {
                let at = rng.below(bytes.len() as u32) as usize;
                bytes[at] = match rng.below(4) {
                    // A digit for a digit keeps the JSON whole and changes what it says.
                    0 | 1 if bytes[at].is_ascii_digit() => b'0' + rng.below(10) as u8,
                    2 => bytes[at] ^ (1 << rng.below(8)),
                    _ => rng.below(256) as u8,
                };
            }
            read += usize::from(parse_glb(&bytes).is_ok());
        }
        assert!(read > 1000, "most damage must reach past the JSON for this to test anything: {read}");
    }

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
        glb(&doc, &bin)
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

    /// A vertex names its joint in 16 bits, so a skeleton of more is refused, not wrapped round.
    #[test]
    fn more_joints_than_a_vertex_can_name_are_refused() {
        let nodes: Vec<Value> = (0..65_536).map(|_| json!({})).chain([json!({ "mesh": 0 })]).collect();
        let refused = parse_glb(&triangle(json!(nodes), &(0..65_536).collect::<Vec<_>>())).unwrap_err();
        assert_eq!(refused, "65536 joints (at most 65535)");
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
