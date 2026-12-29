//! Recipes: what an author (human or model) writes. JSON files, composed with `include`, resolved
//! into a [`Model`] with every name checked, every mirror expanded and every point absolute.
//!
//! The format is documented on the crate ([`crate`]); this module is its exact definition. Unknown
//! fields are refused, so a typo is an error that names the field, never a silent default.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use integra_math::color::hex_linear;
use serde::Deserialize;

use crate::gltf::{EncodedImage, MeshAsset};
use crate::math::{Quat, V3};

mod resolve;

/// The most materials one model may use (the renderer's palette size).
pub const MAX_MATERIALS: usize = 24;
/// The most decals one model may use.
pub const MAX_DECALS: usize = 8;
/// The most bones one skeleton may have (the renderer's skinning palette size).
pub const MAX_BONES: usize = 64;
/// Voxel size used when a recipe names none, in metres.
pub const DEFAULT_RESOLUTION: f32 = 0.01;

/// Where recipe files and the files they name (SVGs, meshes, images) come from: a directory, files
/// compiled into a binary, an agent's in-memory edits. Paths are `/`-separated and relative to the
/// root of the set.
pub trait Files {
    /// A text file (recipes, SVGs).
    fn read(&self, path: &str) -> Option<String>;
    /// A binary file (meshes, images). By default, the text file's bytes.
    fn read_bytes(&self, path: &str) -> Option<Vec<u8>> {
        self.read(path).map(String::into_bytes)
    }
}

impl<F: Fn(&str) -> Option<String>> Files for F {
    fn read(&self, path: &str) -> Option<String> {
        self(path)
    }
}

/// Files from two functions: one for text, one for binary files.
pub struct FileSet<T, B> {
    pub text: T,
    pub bytes: B,
}

impl<T: Fn(&str) -> Option<String>, B: Fn(&str) -> Option<Vec<u8>>> Files for FileSet<T, B> {
    fn read(&self, path: &str) -> Option<String> {
        (self.text)(path)
    }

    fn read_bytes(&self, path: &str) -> Option<Vec<u8>> {
        (self.bytes)(path)
    }
}

/// A recipe error: which file, and what is wrong in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    pub file: String,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file, self.message)
    }
}

impl std::error::Error for Error {}

fn error(file: &str, message: impl Into<String>) -> Error {
    Error { file: file.to_string(), message: message.into() }
}

// ---- the file format ----------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecipeFile {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    include: Vec<String>,
    #[serde(default)]
    resolution: Option<f32>,
    #[serde(default)]
    bones: Vec<BoneSpec>,
    #[serde(default)]
    materials: BTreeMap<String, MaterialSpec>,
    #[serde(default)]
    parts: Vec<PartSpec>,
    #[serde(default)]
    decals: Vec<DecalSpec>,
    #[serde(default)]
    meshes: Vec<MeshSpec>,
    /// Surface detail baking: `true`, `false` or settings (see [`crate::detail`]).
    #[serde(default)]
    detail: Option<crate::detail::DetailSpec>,
    #[serde(default)]
    hair: Option<crate::hair::HairSpec>,
    /// Simulated garment pieces (see [`crate::cloth`]).
    #[serde(default)]
    cloth: Vec<crate::cloth::PieceSpec>,
    /// Names of included parts, decals, meshes or cloth pieces to drop.
    #[serde(default)]
    remove: Vec<String>,
    /// Bake only these (an attachment): see [`Keep`].
    #[serde(default)]
    keep: Option<KeepSpec>,
    /// What it is drawn as far off, besides its levels of detail: see [`crate::far`].
    #[serde(default)]
    far: Option<crate::far::FarSpec>,
    /// The whole model made this many times bigger at bake (see [`Model::scale`]).
    #[serde(default)]
    scale: Option<f32>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeepSpec {
    #[serde(default)]
    hair: bool,
    #[serde(default)]
    parts: Vec<String>,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BoneSpec {
    name: String,
    #[serde(default)]
    parent: Option<String>,
    /// Its joint at rest: a point in model space (`[x, y, z]`), another bone's joint, or an offset
    /// from one (which follows that joint wherever a mesh's morphs put it).
    at: Point,
    #[serde(default)]
    mirror: bool,
    /// Gear hangs from it, kept out of the body it is worn on (see [`crate::sling`]).
    #[serde(default)]
    slung: bool,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MaterialSpec {
    color: String,
    #[serde(default = "default_rim")]
    rim: f32,
    #[serde(default)]
    outline: Option<String>,
    #[serde(default = "one")]
    outline_width: f32,
    #[serde(default)]
    roughness: Option<f32>,
    #[serde(default)]
    metalness: Option<f32>,
    #[serde(default)]
    subsurface: Option<f32>,
    #[serde(default)]
    sheen: Option<f32>,
    #[serde(default)]
    anisotropy: Option<f32>,
    #[serde(default)]
    coat: Option<f32>,
    #[serde(default)]
    coat_roughness: Option<f32>,
    #[serde(default)]
    emissive: f32,
    /// A physically plausible material by name (`cotton`, `leather`, `steel`, ...): defaults for
    /// the surface factors this spec leaves out, and detail layers.
    #[serde(default)]
    preset: Option<String>,
    /// Detail layers baked into the surface (replacing the preset's).
    #[serde(default)]
    detail: Option<Vec<crate::detail::LayerSpec>>,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

fn one() -> f32 {
    1.0
}

fn default_rim() -> f32 {
    0.35
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    /// Union with what came before, smoothed over `blend` metres.
    #[default]
    Add,
    /// Carve out of what came before; the cut surface takes `material` if one is given.
    Subtract,
    /// Keep only what is inside both.
    Intersect,
    /// No shape change: recolour the surface inside this shape.
    Paint,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartSpec {
    #[serde(default)]
    name: Option<String>,
    bone: String,
    shape: ShapeSpec,
    #[serde(default)]
    material: Option<String>,
    #[serde(default)]
    op: Op,
    #[serde(default)]
    blend: f32,
    /// Degrees about X, then Y, then Z, around the shape's centre.
    #[serde(default)]
    rotate: Option<V3>,
    /// Hollow it: keep a skin this thick around the surface.
    #[serde(default)]
    shell: Option<f32>,
    /// Worn on the imported body: its surface pushed out this far, inside the shape.
    #[serde(default)]
    skin: Option<f32>,
    /// Keep only the part of the shape inside this box.
    #[serde(default)]
    clip: Option<ClipSpec>,
    #[serde(default)]
    mirror: bool,
    /// Detail layers for the surface this part decides (on top of its material's).
    #[serde(default)]
    detail: Vec<crate::detail::LayerSpec>,
    /// Cloth cannot pass it (gear: a sword, a scabbard, a gourd, a plate); see [`crate::cloth`].
    #[serde(default)]
    collider: bool,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

/// An axis-aligned box (model axes, not rotated with the part).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipSpec {
    #[serde(default)]
    c: Point,
    half: V3,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum ShapeSpec {
    Sphere {
        #[serde(default)]
        c: Point,
        r: f32,
    },
    Ellipsoid {
        #[serde(default)]
        c: Point,
        r: V3,
    },
    Capsule {
        a: Point,
        b: Point,
        r: f32,
        #[serde(default)]
        rb: Option<f32>,
    },
    Box {
        #[serde(default)]
        c: Point,
        half: V3,
        #[serde(default)]
        round: f32,
    },
    Cylinder {
        a: Point,
        b: Point,
        r: f32,
        #[serde(default)]
        round: f32,
    },
    Torus {
        #[serde(default)]
        c: Point,
        major: f32,
        minor: f32,
    },
}

/// A point: an offset from the part's bone joint (`[x, y, z]`), another joint (`"forearm.l"`), or
/// an offset from another joint (`{"joint": "forearm.l", "offset": [0, 0.02, 0]}`).
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Point {
    Offset(V3),
    Joint(String),
    JointOffset { joint: String, offset: V3 },
}

impl Point {
    /// The same point on the other side (x negated, `.l` and `.r` joints swapped).
    fn mirrored(&self) -> Point {
        match self {
            Point::Offset(o) => Point::Offset(o.mirror_x()),
            Point::Joint(name) => Point::Joint(mirror_name(name)),
            Point::JointOffset { joint, offset } => {
                Point::JointOffset { joint: mirror_name(joint), offset: offset.mirror_x() }
            }
        }
    }
}

impl Default for Point {
    fn default() -> Point {
        Point::Offset(V3::ZERO)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DecalSpec {
    name: String,
    svg: String,
    bone: String,
    at: Point,
    facing: V3,
    #[serde(default = "up")]
    up: V3,
    size: [f32; 2],
    #[serde(default = "default_depth")]
    depth: f32,
    #[serde(default)]
    materials: Vec<String>,
    #[serde(default = "default_pixels")]
    pixels: u32,
    #[serde(default)]
    mirror: bool,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

fn up() -> V3 {
    V3::Y
}

/// A mesh's `grain`: bump size and height, metres.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GrainSpec {
    scale: f32,
    depth: f32,
}

/// An imported mesh (glTF binary), placed as it is: its units and axes must be the model's.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MeshSpec {
    name: String,
    /// The `.glb`, relative to this recipe (resolved against it when the file is merged). None: a
    /// patch to the included mesh of this name (see [`MeshSpec::patch`]).
    #[serde(default)]
    file: Option<String>,
    /// Morph target weights, by target name (usually 0..1; negative goes the other way).
    #[serde(default)]
    morphs: BTreeMap<String, f32>,
    /// Take the skeleton from the mesh's joints (default). `false`: bind its joints, by name, to
    /// bones the recipe declares.
    #[serde(default)]
    skeleton: Option<bool>,
    /// Rename joints: mesh joint name → recipe bone name.
    #[serde(default)]
    bones: BTreeMap<String, String>,
    /// Gear made for another mesh of the recipe at rest (`"worn": "body"`: boots shaped round the
    /// body's own feet): see [`MeshInstance::worn`].
    #[serde(default)]
    worn: Option<String>,
    /// Mesh material name → recipe material name (default: the same name). A recipe material
    /// tints the texture to its colour; a mesh material the recipe does not define becomes one.
    #[serde(default)]
    materials: BTreeMap<String, String>,
    /// Mesh material name → an image (PNG/JPEG, relative to this recipe) replacing its base colour.
    #[serde(default)]
    textures: BTreeMap<String, String>,
    /// Mesh materials whose triangles are left out (a proxy the recipe replaces: brows drawn as
    /// hair cards instead).
    #[serde(default)]
    hide: Option<Vec<String>>,
    /// Drop the mesh's triangles that the recipe's parts cover (clothes over skin), and pull what
    /// is left under their surface this far inwards (metres; default 0.012). `false` keeps all.
    #[serde(default)]
    cull: Option<CullSpec>,
    /// Longest side of its textures, in texels (default: as stored).
    #[serde(default)]
    texture_size: Option<u32>,
    /// 0..1: ambient occlusion from the mesh itself, baked into its textures (creases: an
    /// armpit, the navel, between the fingers; default 0, none). See [`crate::surface`].
    #[serde(default)]
    occlusion: Option<f32>,
    /// Fine bumps baked into its normal map (skin's grain, hide's, stone's): their size and height in
    /// metres. What is finer than its texels the renderer goes on with, close up.
    #[serde(default)]
    grain: Option<GrainSpec>,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum CullSpec {
    On(bool),
    Margin(f32),
}

impl MeshSpec {
    /// Paths as written are relative to the recipe that wrote them: make them relative to the
    /// root of the file set, so a patch from another file can add to them.
    fn rooted(mut self, recipe: &str) -> MeshSpec {
        self.file = self.file.map(|f| join(recipe, &f));
        for image in self.textures.values_mut() {
            *image = join(recipe, image);
        }
        self
    }

    /// Apply `patch` (a mesh entry with this name and no `file`): its morphs, material renames and
    /// textures are set over these, its `hide`, `cull`, `texture_size`, `occlusion` and `grain`
    /// replace these if given.
    /// The skeleton, joint renames and what it is worn on are the mesh's own: a patch cannot
    /// change them.
    fn patch(&mut self, patch: MeshSpec) -> Result<(), String> {
        if patch.skeleton.is_some() || !patch.bones.is_empty() || patch.worn.is_some() {
            return Err("a patch (no `file`) cannot change `skeleton`, `bones` or `worn`".into());
        }
        self.morphs.extend(patch.morphs);
        self.materials.extend(patch.materials);
        self.textures.extend(patch.textures);
        if patch.hide.is_some() {
            self.hide = patch.hide;
        }
        if patch.cull.is_some() {
            self.cull = patch.cull;
        }
        if patch.texture_size.is_some() {
            self.texture_size = patch.texture_size;
        }
        if patch.occlusion.is_some() {
            self.occlusion = patch.occlusion;
        }
        if patch.grain.is_some() {
            self.grain = patch.grain;
        }
        Ok(())
    }
}

/// How far inwards culling pulls mesh vertices near a covering part, by default.
pub const DEFAULT_CULL_MARGIN: f32 = 0.012;

fn default_depth() -> f32 {
    0.08
}

fn default_pixels() -> u32 {
    256
}

// ---- resolved model -----------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    /// The joint, in the rest pose, in model space (metres; Y up, the model faces +Z, its feet at
    /// y = 0, its left side at +X).
    pub at: V3,
}

/// Bones ordered so every parent comes before its children.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skeleton {
    pub bones: Vec<Bone>,
}

impl Skeleton {
    pub fn find(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name == name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: String,
    /// Linear RGB.
    pub color: [f32; 3],
    /// Strength of the stylised rim light along the lit silhouette.
    pub rim: f32,
    /// Linear RGB outline colour.
    pub outline: [f32; 3],
    /// Outline width as a multiple of the frame's line width (0: never outlined). Outlines are
    /// off unless the frame asks for them.
    pub outline_width: f32,
    /// Microfacet roughness 0..1 (perceptual; 0 mirror, 1 chalk). Defaults to 0.8.
    pub roughness: f32,
    /// 0 dielectric, 1 metal (the colour becomes the specular colour).
    pub metalness: f32,
    /// 0..1: light scattering under the surface (skin, wax, leaves): softer, warmer terminator.
    pub subsurface: f32,
    /// 0..1: velvet-like grazing sheen of fabric.
    pub sheen: f32,
    /// 0..1: highlights stretched across strands (hair), Kajiya-Kay style.
    pub anisotropy: f32,
    /// 0..1: a thin clear layer over the surface (the tear film over an eye, the oily layer over
    /// skin, varnish): a second, sharper specular lobe that also takes the eye light (catchlights).
    pub coat: f32,
    /// Roughness of the coat's lobe (default 0.1).
    pub coat_roughness: f32,
    /// Light the surface emits, as a multiple of its colour (glows, blooms).
    pub emissive: f32,
    /// Detail layers baked into its surface (from `detail`, or its preset's).
    pub detail: Vec<crate::detail::Layer>,
}

/// The recipe defaults (what a material spec that names only a colour gets), white.
impl Default for Material {
    fn default() -> Material {
        Material {
            name: String::new(),
            color: [1.0; 3],
            rim: default_rim(),
            outline: [0.22; 3],
            outline_width: 1.0,
            // Not 0: an untextured surface with zero roughness would be a mirror.
            roughness: 0.8,
            metalness: 0.0,
            subsurface: 0.0,
            sheen: 0.0,
            anisotropy: 0.0,
            coat: 0.0,
            coat_roughness: default_coat_roughness(),
            emissive: 0.0,
            detail: Vec::new(),
        }
    }
}

/// The coat's roughness when a material gives none: a wet film.
pub fn default_coat_roughness() -> f32 {
    0.1
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Sphere {
        c: V3,
        r: f32,
    },
    Ellipsoid {
        c: V3,
        r: V3,
    },
    /// A capsule, or a cone with rounded ends when the radii differ.
    RoundCone {
        a: V3,
        b: V3,
        ra: f32,
        rb: f32,
    },
    Box {
        c: V3,
        half: V3,
        round: f32,
    },
    Cylinder {
        a: V3,
        b: V3,
        r: f32,
        round: f32,
    },
    Torus {
        c: V3,
        major: f32,
        minor: f32,
    },
}

impl Shape {
    /// The centre of a sphere enclosing the shape (also the pivot of `rotate`), and its radius.
    pub fn bounding_sphere(&self) -> (V3, f32) {
        match *self {
            Shape::Sphere { c, r } => (c, r),
            Shape::Ellipsoid { c, r } => (c, r.max_element()),
            Shape::RoundCone { a, b, ra, rb } => ((a + b) * 0.5, (b - a).length() * 0.5 + ra.max(rb)),
            Shape::Box { c, half, .. } => (c, half.length()),
            Shape::Cylinder { a, b, r, .. } => {
                let h = (b - a).length() * 0.5;
                ((a + b) * 0.5, (h * h + r * r).sqrt())
            }
            Shape::Torus { c, major, minor } => (c, major + minor),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    pub bone: usize,
    pub shape: Shape,
    /// Rotation about the bounding-sphere centre (identity when the recipe has no `rotate`).
    pub rotation: Quat,
    pub material: Option<u8>,
    pub op: Op,
    pub blend: f32,
    pub shell: Option<f32>,
    /// Worn on the imported meshes (`"skin"`): their surface this many metres out, kept inside
    /// the shape (see [`crate::skin`]).
    pub skin: Option<f32>,
    /// Axis-aligned box the shape is cut to: (centre, half extents).
    pub clip: Option<(V3, V3)>,
    /// The recipe file that defined it.
    pub file: String,
    /// Detail layers for the surface it decides.
    pub detail: Vec<crate::detail::Layer>,
    /// Cloth collides with it (`"collider": true`; a solid `add` part, not a torus).
    pub collider: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Decal {
    pub name: String,
    pub svg: String,
    /// The SVG's path, for messages.
    pub source: String,
    pub bone: usize,
    pub origin: V3,
    /// Unit vector out of the surface the decal lies on.
    pub facing: V3,
    pub up: V3,
    pub right: V3,
    pub size: [f32; 2],
    pub depth: f32,
    /// Bit `i` set: applies to material `i`.
    pub materials: u32,
    pub pixels: u32,
    /// Mirror the image left to right (set on the mirrored copy of a mirrored decal).
    pub flip: bool,
}

/// An imported mesh in a model: the asset, and how this model uses it.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshInstance {
    pub name: String,
    /// The `.glb` it came from.
    pub file: String,
    pub asset: Arc<MeshAsset>,
    /// Per asset morph target, its weight.
    pub morphs: Vec<f32>,
    /// Per asset joint, the skeleton bone it binds to.
    pub bones: Vec<usize>,
    /// Per asset material, the model material it draws with; none for one never drawn (`hide`, and
    /// no other use of it).
    pub materials: Vec<Option<u8>>,
    /// Per asset material, the colour its texture is tinted to (average), if the recipe set one.
    pub tints: Vec<Option<[f32; 3]>>,
    /// Per asset material, an image replacing its base colour texture.
    pub textures: Vec<Option<EncodedImage>>,
    /// Per asset material: the model material was made from it (its colour is the texture's).
    pub derived: Vec<bool>,
    /// Per asset material: its triangles are left out (`hide`).
    pub hidden: Vec<bool>,
    /// Culling under parts: the inward pull in metres, or `None` to keep every triangle.
    pub cull: Option<f32>,
    /// Gear worn on another of the model's meshes (its index in [`Model::meshes`]), made for that
    /// mesh at rest: at bake each vertex moves as the surface nearest it does under that mesh's
    /// morphs (one pair of boots fits every build), takes that mesh's skin weights there (it
    /// moves with the skin under it; its own joints are not used and it needs none), and it
    /// covers that mesh (its triangles inside the gear are dropped, as parts drop them). `paint`
    /// parts leave it alone and `skin` parts are worn on the body, not on it.
    pub worn: Option<usize>,
    /// Longest texture side, in texels.
    pub texture_size: Option<u32>,
    /// Occlusion and grain baked into its textures.
    pub surface: crate::surface::Settings,
}

/// A resolved recipe, ready to bake.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub name: String,
    /// The recipe file it was loaded from (its includes are elsewhere).
    pub file: String,
    pub resolution: f32,
    pub skeleton: Skeleton,
    /// Its slung bones (`"slung": true`), whose gear is kept out of the body: see [`crate::sling`].
    pub slung: Vec<usize>,
    pub materials: Vec<Material>,
    pub parts: Vec<Part>,
    pub decals: Vec<Decal>,
    pub meshes: Vec<MeshInstance>,
    /// Surface detail baking (UV charts, normal / occlusion / colour maps), when on.
    pub detail: Option<crate::detail::Settings>,
    /// Hair cards to generate at bake (the recipe's `hair`).
    pub hair: Option<crate::hair::Hair>,
    /// Simulated garment pieces (the recipe's `cloth`, mirrors expanded).
    pub cloth: Vec<crate::cloth::Piece>,
    /// What of it to bake, if not all of it (the recipe's `keep`).
    pub keep: Option<Keep>,
    /// The least share of its strand hair drawn, however small it is on screen, if it says (the
    /// recipe's `far`: [`crate::far::FarSpec`]).
    pub least_strands: Option<f32>,
    /// How many times bigger than it is made the whole of it is baked (the recipe's `scale`, 1
    /// if none): its surface, its hair cards and its skeleton's joints, so a body made at life
    /// size (a human's mesh, its morphs and gear) is posed and drawn as a giant of it, its feet
    /// still at y = 0, by the same clips (a clip's root moves in leg lengths). Not with cloth,
    /// strand hair or slung gear, which keep lengths of their own.
    pub scale: f32,
}

/// What an **attachment** keeps of its recipe (`"keep"`): the hair, and parts by name (with their
/// mirrored copies). Everything else is baked into nothing but still shapes what is kept: the
/// hair is pressed under the gear and rests on the body, `skin` parts are worn on the body, and
/// the skeleton is the whole recipe's. So a recipe that includes a character's layers and keeps
/// only its hair (or a mask) bakes a model drawn over that character with its pose's bones.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keep {
    pub hair: bool,
    pub parts: Vec<String>,
}

impl Keep {
    /// Whether a part (by its name; a mirrored copy by its original's) is kept.
    pub fn part(&self, name: &str) -> bool {
        let name = name.trim_end_matches(" (mirrored)");
        self.parts.iter().any(|p| p == name)
    }
}

impl Model {
    pub fn material(&self, name: &str) -> Option<u8> {
        self.materials.iter().position(|m| m.name == name).map(|i| i as u8)
    }
}

// ---- loading -----------------------------------------------------------------------------------

/// Load the recipe at `path` and everything it includes, and resolve it.
pub fn load(path: &str, files: &dyn Files) -> Result<Model, Error> {
    let mut merged = Merged::default();
    let mut stack = Vec::new();
    merge_file(path, files, &mut merged, &mut stack)?;
    resolve::model(path, merged, files)
}

/// Everything a recipe and its includes add up to, still by name.
#[derive(Default)]
struct Merged {
    name: Option<String>,
    resolution: Option<f32>,
    bones: Vec<(String, BoneSpec)>,
    materials: BTreeMap<String, (String, MaterialSpec)>,
    parts: Vec<(String, PartSpec)>,
    decals: Vec<(String, DecalSpec)>,
    meshes: Vec<(String, MeshSpec)>,
    detail: Option<crate::detail::DetailSpec>,
    hair: Option<(String, crate::hair::HairSpec)>,
    cloth: Vec<(String, crate::cloth::PieceSpec)>,
    keep: Option<KeepSpec>,
    far: Option<crate::far::FarSpec>,
    scale: Option<f32>,
}

fn merge_file(path: &str, files: &dyn Files, merged: &mut Merged, stack: &mut Vec<String>) -> Result<(), Error> {
    if stack.iter().any(|p| p == path) {
        return Err(error(path, format!("includes itself (via {})", stack.join(" → "))));
    }
    let text = files.read(path).ok_or_else(|| {
        let from = stack.last().map_or(String::new(), |p| format!(" (included from {p})"));
        error(path, format!("file not found{from}"))
    })?;
    let file: RecipeFile = serde_json::from_str(&text).map_err(|e| error(path, e.to_string()))?;
    let _ = &file.note;
    stack.push(path.to_string());
    for include in &file.include {
        merge_file(&join(path, include), files, merged, stack)?;
    }
    stack.pop();

    for name in &file.remove {
        let count = |m: &Merged| m.parts.len() + m.decals.len() + m.meshes.len() + m.cloth.len();
        let before = count(merged);
        merged.parts.retain(|(_, p)| p.name.as_deref() != Some(name));
        merged.decals.retain(|(_, d)| d.name != *name);
        merged.meshes.retain(|(_, m)| m.name != *name);
        merged.cloth.retain(|(_, c)| c.name != *name);
        if count(merged) == before {
            return Err(error(path, format!("`remove`: no included part, decal, mesh or cloth is named `{name}`")));
        }
    }
    if file.name.is_some() {
        merged.name = file.name;
    }
    if let Some(hair) = file.hair {
        merged.hair = Some((path.to_string(), hair));
    }
    if file.resolution.is_some() {
        merged.resolution = file.resolution;
    }
    if file.keep.is_some() {
        merged.keep = file.keep;
    }
    if file.far.is_some() {
        merged.far = file.far;
    }
    if file.scale.is_some() {
        merged.scale = file.scale;
    }
    if file.detail.is_some() {
        merged.detail = file.detail;
    }
    for bone in file.bones {
        match merged.bones.iter_mut().find(|(_, b)| b.name == bone.name) {
            Some(existing) => *existing = (path.to_string(), bone),
            None => merged.bones.push((path.to_string(), bone)),
        }
    }
    for (name, material) in file.materials {
        merged.materials.insert(name, (path.to_string(), material));
    }
    for part in file.parts {
        let same = part.name.as_ref().and_then(|n| merged.parts.iter().position(|(_, p)| p.name.as_ref() == Some(n)));
        match same {
            Some(i) => merged.parts[i] = (path.to_string(), part),
            None => merged.parts.push((path.to_string(), part)),
        }
    }
    for decal in file.decals {
        match merged.decals.iter().position(|(_, d)| d.name == decal.name) {
            Some(i) => merged.decals[i] = (path.to_string(), decal),
            None => merged.decals.push((path.to_string(), decal)),
        }
    }
    for mesh in file.meshes {
        let mesh = mesh.rooted(path);
        let same = merged.meshes.iter().position(|(_, m)| m.name == mesh.name);
        match (same, mesh.file.is_some()) {
            (Some(i), true) => merged.meshes[i] = (path.to_string(), mesh),
            (None, true) => merged.meshes.push((path.to_string(), mesh)),
            (Some(i), false) => {
                let name = mesh.name.clone();
                merged.meshes[i].1.patch(mesh).map_err(|e| error(path, format!("mesh `{name}`: {e}")))?;
            }
            (None, false) => {
                return Err(error(
                    path,
                    format!("mesh `{}` has no `file`, and no included mesh has that name to patch", mesh.name),
                ));
            }
        }
    }
    for piece in file.cloth {
        match merged.cloth.iter().position(|(_, c)| c.name == piece.name) {
            Some(i) => merged.cloth[i] = (path.to_string(), piece),
            None => merged.cloth.push((path.to_string(), piece)),
        }
    }
    Ok(())
}

/// `relative` resolved against the directory of `from` (or on its own, if absolute), with `.`
/// and `..` folded.
pub fn join(from: &str, relative: &str) -> String {
    let mut parts: Vec<&str> = if relative.starts_with('/') { vec![""] } else { from.split('/').collect() };
    if !relative.starts_with('/') {
        parts.pop();
    }
    for piece in relative.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// `upper_arm.l` ↔ `upper_arm.r`; names without a side stay as they are.
pub fn mirror_name(name: &str) -> String {
    if let Some(base) = name.strip_suffix(".l") {
        format!("{base}.r")
    } else if let Some(base) = name.strip_suffix(".r") {
        format!("{base}.l")
    } else {
        name.to_string()
    }
}

/// An in-memory file set, handy for tests and tools.
pub fn memory_files(files: &[(&str, &str)]) -> impl Files + use<> {
    let map: HashMap<String, String> = files.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    move |path: &str| map.get(path).cloned()
}
