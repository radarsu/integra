//! Hair: a recipe's `hair` section (guide curves grouped into patches, tails and hand-placed
//! locks) baked into **hair cards**: textured strips with strand alpha, tangents along the
//! strand and normals bent towards the head's volume, in layers (an inner volume layer under the
//! visible locks, and a scalp cap so no skin shows between them), skinned to the head (and, per
//! group, blended towards a secondary bone along the strand).
//!
//! ```text
//! hair spec ──resolve──► Hair ──guides──► cards (strips) ──► Vertex/indices (flag HAIR)
//!                            └──strands──► strand texture regions ──► the model's atlas (AtlasPlan)
//! ```
//!
//! Hair vertices carry [`HAIR`] in [`Vertex::material`] and reuse the decal fields, which hair
//! never needs: `decal_uv = [along, depth]` (0 at the root .. 1 at the tip; 0 against the scalp ..
//! 1 for the outermost locks) and `decal_fade` = a random value per lock. The renderer draws
//! them in a pass of their own (alpha to coverage, strand highlights).
//!
//! The format is documented on the crate ([`crate`], "Hair"); [`HairSpec`] is its definition.

mod cards;
pub(crate) mod coat;
pub mod cover;
mod groom;
mod strands;

use serde::Deserialize;

use crate::bake::Vertex;
use crate::math::V3;
use crate::recipe::{Material, Skeleton, mirror_name};
use crate::texture::Region;

pub use cards::{Cards, Collider, generate, generate_cap};
pub use cover::Cover;
pub use groom::{
    Groom, HEAD_DETAIL, HEAD_SEGMENT, LAST, LOD_STEPS, Lock, MAX_STRANDS, MAX_WIDTH, Pass, StrandPoint, Strands, from_octahedral,
};
pub use strands::{COLUMNS, Column, strand_region};

/// Bit of [`Vertex::material`]: a hair card vertex (see the module docs for what its decal fields
/// hold). Always set together with [`crate::bake::TEXTURED`].
pub const HAIR: u32 = 1 << 17;
/// The most cards one model's hair may have.
pub const MAX_CARDS: usize = 6000;

// ---- the file format ----------------------------------------------------------------------------

/// A recipe's `hair`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HairSpec {
    /// Recipe material for roughness, anisotropy, subsurface (transmission); its colour is the
    /// hair colour when `root`/`tip` are not given.
    pub material: String,
    /// The bone that carries the hair (default `head`); points are offsets from its joint.
    #[serde(default = "head")]
    pub bone: String,
    pub scalp: ScalpSpec,
    /// Colour at the roots and at the tips (default: the material's colour, darker at the root).
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub tip: Option<String>,
    #[serde(default)]
    pub texture: TextureSpec,
    /// How the hair is drawn: `strands` (default: thousands of single strands grown around the
    /// locks at load) or `cards` (textured strips along the locks).
    #[serde(default)]
    pub render: Option<String>,
    #[serde(default)]
    pub strand: StrandSpec,
    pub groups: Vec<GroupSpec>,
    #[serde(default)]
    #[allow(dead_code)]
    pub note: Option<String>,
}

fn head() -> String {
    "head".to_string()
}

/// The head under the hair: an ellipsoid roots sit on and strands stay outside of.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScalpSpec {
    /// Centre, offset from the bone's joint.
    pub c: V3,
    /// Radii. Grown at bake until the head mesh under the hairline fits inside.
    pub r: V3,
    /// Hairline as elevation above the ellipsoid's centre, degrees: `[front, side, back]`.
    #[serde(default = "default_hairline")]
    pub hairline: [f32; 3],
    /// Cover the scalp inside the hairline with a dense short-hair layer (default on).
    #[serde(default = "yes")]
    pub cap: bool,
}

fn default_hairline() -> [f32; 3] {
    [30.0, 12.0, -40.0]
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextureSpec {
    /// Strands drawn across one card (default 60).
    #[serde(default = "default_strands")]
    pub strands: u32,
    /// Fine waviness of single strands, 0..1 (default 0.15).
    #[serde(default = "default_frizz")]
    pub frizz: f32,
    /// Texels along a strand (default 1024; the region is as wide).
    #[serde(default = "default_size")]
    pub size: u32,
}

impl Default for TextureSpec {
    fn default() -> TextureSpec {
        TextureSpec { strands: default_strands(), frizz: default_frizz(), size: default_size() }
    }
}

fn default_strands() -> u32 {
    60
}

fn default_frizz() -> f32 {
    0.15
}

fn default_size() -> u32 {
    1024
}

/// Strand hair settings.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StrandSpec {
    /// Strand width at the root, metres (default 0.00022: real hair is 0.00005..0.00012, and
    /// a little more reads as hair at a screen's resolution).
    #[serde(default)]
    pub width: Option<f32>,
    /// Strands grown per lock (default: the texture's `strands` × 0.6).
    #[serde(default)]
    pub per_lock: Option<u32>,
}

/// A length: one value, or `[min, max]` (each lock picks one).
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(untagged)]
pub enum Range {
    One(f32),
    Between([f32; 2]),
}

impl Range {
    fn get(self) -> (f32, f32) {
        match self {
            Range::One(v) => (v, v),
            Range::Between([a, b]) => (a.min(b), a.max(b)),
        }
    }
}

/// A direction: a vector, or a name.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Direction {
    Vector(V3),
    Named(String),
}

/// One group of locks. Which of `at`, `along` and `locks` it has decides what it is:
/// - `at`: a **patch** of the scalp (a cap of `radius` degrees around the direction `at`) grows
///   `count` locks that go `flow`, rising `lift` off the scalp.
/// - `along`: a **tail** (ponytail, a bundle): `count` cards around the curve through the points,
///   `thickness` metres from it.
/// - `locks`: hand-placed **locks**, each a curve through its points.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupSpec {
    pub name: String,
    #[serde(default)]
    pub at: Option<Direction>,
    /// Patch: angular radius in degrees (default 30).
    #[serde(default)]
    pub radius: Option<f32>,
    #[serde(default)]
    pub along: Option<Vec<V3>>,
    /// Tail: distance of its cards from the curve, metres (default 0.03): the bundle's radius
    /// once it has flared out past its tie (at the root it is gathered to under a third of it).
    #[serde(default)]
    pub thickness: Option<f32>,
    #[serde(default)]
    pub locks: Option<Vec<Vec<V3>>>,
    /// Locks in a patch, cards in a tail (default 12).
    #[serde(default)]
    pub count: Option<u32>,
    /// Patch: where the locks go: a vector, or `out`, `up`, `down`, `back`, `forward`, `left`,
    /// `right` (default `down`).
    #[serde(default)]
    pub flow: Option<Direction>,
    /// Patch: 0 lies flat along the scalp .. 1 stands straight out (default 0.2).
    #[serde(default)]
    pub lift: Option<f32>,
    /// Patch: lock length in metres, or `[min, max]` (default 0.1).
    #[serde(default)]
    pub length: Option<Range>,
    /// Card width at the root, metres (default 0.03).
    #[serde(default)]
    pub width: Option<f32>,
    /// 0 keeps the width to the tip .. 1 ends in a point (default 0.6).
    #[serde(default)]
    pub taper: Option<f32>,
    /// 0 loose strands .. 1 strands gathered into a pointed clump (spikes) (default 0.3).
    #[serde(default)]
    pub clump: Option<f32>,
    /// How much the locks droop under their weight, 0..1 (default 0.3; spikes 0).
    #[serde(default)]
    pub gravity: Option<f32>,
    /// Waves along the lock, 0..1 (default 0).
    #[serde(default)]
    pub curl: Option<f32>,
    /// Randomness of direction, length and width, 0..1 (default 0.3).
    #[serde(default)]
    pub messy: Option<f32>,
    /// Strand hair: strands per lock as a multiple of the hair's (default 1; small locks such as a
    /// beard's want fewer).
    #[serde(default)]
    pub density: Option<f32>,
    /// Crossed cards per lock: 1 a flat strip, 2–3 a lock with volume from every side (default 1;
    /// spikes 2).
    #[serde(default)]
    pub cards: Option<u32>,
    /// Add an inner, denser layer under the locks (default true for patches and tails).
    #[serde(default)]
    pub volume: Option<bool>,
    /// The tips follow this bone (the roots stay on the hair's bone), for secondary motion.
    #[serde(default)]
    pub bone: Option<String>,
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub tip: Option<String>,
    /// The locks pass over what the head wears (bangs falling over a headband, a ponytail past
    /// the band's knot) instead of being pressed under it (default: tails over, everything else
    /// under, unless a lock runs well clear of it anyway).
    #[serde(default)]
    pub over: Option<bool>,
    /// Also add the group mirrored to the other side (x negated).
    #[serde(default)]
    pub mirror: bool,
    #[serde(default)]
    pub seed: u32,
    #[serde(default)]
    #[allow(dead_code)]
    pub note: Option<String>,
}

// ---- resolved -----------------------------------------------------------------------------------

/// A model's hair, resolved: model space, bone and material indices, linear colours.
#[derive(Clone, Debug, PartialEq)]
pub struct Hair {
    pub material: u8,
    pub bone: usize,
    pub scalp: Scalp,
    pub cap: bool,
    pub root: [f32; 3],
    pub tip: [f32; 3],
    pub roughness: f32,
    pub transmission: f32,
    pub strands: u32,
    pub frizz: f32,
    pub size: u32,
    /// Drawn as strands (a [`Groom`]) rather than cards.
    pub as_strands: bool,
    /// Strand width at the root, metres.
    pub strand_width: f32,
    pub strands_per_lock: u32,
    pub groups: Vec<Group>,
}

/// The head under the hair, model space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scalp {
    pub c: V3,
    pub r: V3,
    /// Hairline elevation, radians: front, side, back.
    pub hairline: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Patch { at: V3, radius: f32, flow: Option<V3>, lift: f32, length: (f32, f32) },
    Tail { along: Vec<V3>, thickness: f32 },
    Locks(Vec<Vec<V3>>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    pub kind: Kind,
    /// The bone the tips follow.
    pub bone: usize,
    pub count: u32,
    pub width: f32,
    pub taper: f32,
    pub clump: f32,
    pub gravity: f32,
    pub curl: f32,
    pub messy: f32,
    /// Strands per lock, as a multiple of the hair's.
    pub density: f32,
    pub cards: u32,
    pub volume: bool,
    /// Passes over what the head wears.
    pub over: bool,
    /// Linear RGB.
    pub root: [f32; 3],
    pub tip: [f32; 3],
    pub seed: u32,
}

fn named(name: &str) -> Option<V3> {
    Some(match name {
        "top" | "up" => V3::Y,
        "down" => -V3::Y,
        "front" => V3::new(0.0, 0.45, 1.0),
        "forward" => V3::Z,
        "back" => -V3::Z,
        "crown" => V3::new(0.0, 0.75, -0.65),
        "nape" => V3::new(0.0, -0.3, -1.0),
        "left" => V3::X,
        "right" => -V3::X,
        "temple.l" => V3::new(0.75, 0.35, 0.55),
        "temple.r" => V3::new(-0.75, 0.35, 0.55),
        "side.l" => V3::new(1.0, 0.2, -0.1),
        "side.r" => V3::new(-1.0, 0.2, -0.1),
        _ => return None,
    })
}

fn direction(d: &Direction, what: &str, out_ok: bool) -> Result<Option<V3>, String> {
    match d {
        Direction::Vector(v) if v.length() > 1e-6 => Ok(Some(v.normalize())),
        Direction::Vector(_) => Err(format!("`{what}` is a zero vector")),
        Direction::Named(n) if n == "out" && out_ok => Ok(None),
        Direction::Named(n) => named(n).map(|v| Some(v.normalize())).ok_or_else(|| {
            format!(
                "`{what}`: unknown direction `{n}` (a vector, or top, down, front, forward, back, crown, nape, left, right, temple.l, temple.r, side.l, side.r{})",
                if out_ok { ", out" } else { "" }
            )
        }),
    }
}

fn colour(spec: &Option<String>, what: &str) -> Result<Option<[f32; 3]>, String> {
    match spec {
        None => Ok(None),
        Some(c) => integra_math::color::hex_linear(c).map(Some).map_err(|e| format!("`{what}`: colour `{c}`: {e}")),
    }
}

/// Resolve a recipe's hair against its skeleton and materials. Errors name the group.
pub fn resolve(spec: &HairSpec, skeleton: &Skeleton, materials: &[Material]) -> Result<Hair, String> {
    let material = materials
        .iter()
        .position(|m| m.name == spec.material)
        .ok_or_else(|| format!("unknown material `{}`", spec.material))?;
    let m = &materials[material];
    let bone = skeleton.find(&spec.bone).ok_or_else(|| format!("unknown bone `{}`", spec.bone))?;
    let joint = skeleton.bones[bone].at;
    if spec.scalp.r.min(V3::splat(1.0)).x <= 0.0 || spec.scalp.r.y <= 0.0 || spec.scalp.r.z <= 0.0 {
        return Err("`scalp.r`: radii must be positive".into());
    }
    let root = colour(&spec.root, "root")?.unwrap_or(m.color.map(|c| c * 0.45));
    let tip = colour(&spec.tip, "tip")?.unwrap_or(m.color.map(|c| (c * 1.15).min(1.0)));
    let mut hair = Hair {
        material: material as u8,
        bone,
        scalp: Scalp { c: joint + spec.scalp.c, r: spec.scalp.r, hairline: spec.scalp.hairline.map(f32::to_radians) },
        cap: spec.scalp.cap,
        root,
        tip,
        roughness: m.roughness,
        transmission: if m.subsurface > 0.0 { m.subsurface } else { 0.6 },
        strands: spec.texture.strands.clamp(4, 160),
        frizz: spec.texture.frizz.clamp(0.0, 1.0),
        size: spec.texture.size.clamp(64, 2048),
        as_strands: match spec.render.as_deref() {
            None | Some("strands") => true,
            Some("cards") => false,
            Some(other) => return Err(format!("`render`: `{other}` (strands or cards)")),
        },
        strand_width: spec.strand.width.unwrap_or(0.0004).clamp(0.00003, MAX_WIDTH),
        strands_per_lock: spec
            .strand
            .per_lock
            .unwrap_or((spec.texture.strands.clamp(4, 160) as f32 * 0.9).round() as u32)
            .clamp(1, 400),
        groups: Vec::new(),
    };
    for g in &spec.groups {
        let fail = |e: String| format!("group `{}`: {e}", g.name);
        let kinds = [g.at.is_some(), g.along.is_some(), g.locks.is_some()].iter().filter(|k| **k).count();
        if kinds != 1 {
            return Err(fail("give exactly one of `at` (a patch), `along` (a tail) or `locks`".into()));
        }
        let tip_bone = match &g.bone {
            Some(b) => skeleton.find(b).ok_or_else(|| fail(format!("unknown bone `{b}`")))?,
            None => bone,
        };
        let point = |p: V3| joint + p;
        let spiky = g.clump.unwrap_or(0.3) > 0.7;
        let kind = if let Some(at) = &g.at {
            let at = direction(at, "at", false).map_err(fail)?.unwrap();
            let flow = match &g.flow {
                Some(f) => direction(f, "flow", true).map_err(fail)?,
                None => Some(-V3::Y),
            };
            let (lo, hi) = g.length.unwrap_or(Range::One(0.1)).get();
            if lo <= 0.0 {
                return Err(fail("`length` must be positive".into()));
            }
            Kind::Patch {
                at,
                radius: g.radius.unwrap_or(30.0).clamp(0.0, 180.0).to_radians(),
                flow,
                lift: g.lift.unwrap_or(0.2).clamp(0.0, 1.0),
                length: (lo, hi),
            }
        } else if let Some(along) = &g.along {
            if along.len() < 2 {
                return Err(fail("`along` needs at least two points".into()));
            }
            Kind::Tail {
                along: along.iter().map(|&p| point(p)).collect(),
                thickness: g.thickness.unwrap_or(0.03).max(0.0),
            }
        } else {
            let locks = g.locks.as_ref().unwrap();
            if locks.iter().any(|l| l.len() < 2) {
                return Err(fail("every lock needs at least two points".into()));
            }
            Kind::Locks(locks.iter().map(|l| l.iter().map(|&p| point(p)).collect()).collect())
        };
        let tail = matches!(kind, Kind::Tail { .. });
        let group = Group {
            name: g.name.clone(),
            volume: g.volume.unwrap_or(!matches!(kind, Kind::Locks(_))),
            kind,
            bone: tip_bone,
            count: g.count.unwrap_or(12).clamp(1, 400),
            width: g.width.unwrap_or(0.03).max(0.001),
            taper: g.taper.unwrap_or(0.6).clamp(0.0, 1.0),
            clump: g.clump.unwrap_or(0.3).clamp(0.0, 1.0),
            gravity: g.gravity.unwrap_or(if spiky { 0.0 } else { 0.3 }).clamp(0.0, 1.0),
            curl: g.curl.unwrap_or(0.0).clamp(0.0, 1.0),
            messy: g.messy.unwrap_or(0.3).clamp(0.0, 1.0),
            density: g.density.unwrap_or(1.0).clamp(0.01, 10.0),
            cards: g.cards.unwrap_or(if spiky { 2 } else { 1 }).clamp(1, 4),
            over: g.over.unwrap_or(tail),
            root: colour(&g.root, "root").map_err(fail)?.unwrap_or(root),
            tip: colour(&g.tip, "tip").map_err(fail)?.unwrap_or(tip),
            seed: g.seed,
        };
        if g.mirror {
            let mut twin = group.clone();
            twin.name = format!("{} (mirrored)", group.name);
            if let Some(b) = &g.bone {
                let name = mirror_name(b);
                twin.bone = skeleton.find(&name).ok_or_else(|| fail(format!("unknown bone `{name}` (mirror)")))?;
            }
            let mirror_point = |p: V3| joint + (p - joint).mirror_x();
            twin.kind = match &group.kind {
                Kind::Patch { at, radius, flow, lift, length } => Kind::Patch {
                    at: at.mirror_x(),
                    radius: *radius,
                    flow: flow.map(V3::mirror_x),
                    lift: *lift,
                    length: *length,
                },
                Kind::Tail { along, thickness } => {
                    Kind::Tail { along: along.iter().map(|&p| mirror_point(p)).collect(), thickness: *thickness }
                }
                Kind::Locks(locks) => {
                    Kind::Locks(locks.iter().map(|l| l.iter().map(|&p| mirror_point(p)).collect()).collect())
                }
            };
            hair.groups.push(group);
            hair.groups.push(twin);
        } else {
            hair.groups.push(group);
        }
    }
    Ok(hair)
}

// ---- baking -------------------------------------------------------------------------------------

/// What baking hair adds to a model's report.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub cards: usize,
    pub triangles: usize,
    /// Strands the groom grows (strand hair).
    pub strands: usize,
    pub warnings: Vec<String>,
}

/// Hair baked for a model: cards to append to its vertices (`uv` local to their strand
/// region, 0..1 across it) and the strand texture regions they sample, which baking places in the
/// model's atlas with its other images ([`crate::texture::AtlasPlan`]).
pub(crate) struct Baked {
    /// Strand hair: the locks to grow strands around (cards then hold only the scalp cap).
    pub groom: Option<Groom>,
    pub vertices: Vec<Vertex>,
    /// Indices into [`Baked::vertices`].
    pub indices: Vec<u32>,
    /// Per vertex, its region in [`Baked::regions`].
    pub vertex_regions: Vec<u32>,
    pub regions: Vec<Region>,
    pub stats: Stats,
}

/// Bake `hair` for a model: fit the scalp around `head` (the imported mesh's vertices), generate
/// the cards (strand hair: the scalp cap, and the groom), give them centres of rotation
/// ([`crate::deform`]) and make their strand textures. `gear` is the signed distance (negative
/// inside) of what is worn on the hair's bone (a headband, its plate, a mask): strand hair is
/// pressed under it ([`Cover`]). `other` is that of what is worn elsewhere (a collar, a scarf, a
/// hood): locks rest on it rather than pass through. `hooded`: what the head wears is a hood over
/// it all, which every lock passes under, whatever its group says (and those wholly under it are
/// left out: a ponytail under a hood is not grown).
pub(crate) fn bake(
    hair: &Hair,
    head: &[Vertex],
    gear: &dyn Fn(V3) -> f32,
    other: &dyn Fn(V3) -> f32,
    hooded: bool,
) -> Baked {
    let mut hair = hair.clone();
    hair.scalp = fit_scalp(&hair, head);
    let reach = hair.scalp.r.max_element() * 3.0;
    let body = head
        .iter()
        .map(|v| (V3::from(v.position), V3::from(v.normal)))
        .filter(|(p, _)| (*p - hair.scalp.c).length() < reach);
    let collider = Collider::new(body, 0.02);
    let (cards, groom) = if hair.as_strands {
        let skin = |p: V3| collider.nearest(p).map_or(f32::INFINITY, |(q, n)| (p - q).dot(n));
        let cover = Cover::build(&hair.scalp, gear, (!head.is_empty()).then_some(&skin as &dyn Fn(V3) -> f32));
        let shell = cover.as_ref().map(|c| c.shell(&hair.scalp));
        let mut guides = cards::guides(&hair, Some(&collider), shell.as_ref());
        for g in &mut guides {
            root_on_skin(&mut g.points, &collider);
            for p in g.points.iter_mut().skip(1) {
                *p = rest_on(other, *p, 0.003);
            }
        }
        let mut cap = generate_cap(&hair, Some(&collider));
        // The cap lies on the skull, not on the ellipsoid (well off it at the temples), and is
        // pressed under what is worn with the rest of the hair.
        for v in &mut cap.vertices {
            let p = V3::from(v.position);
            let p = match &shell {
                Some(shell) => shell.apply(shell.onto_skin(p, SKIN_GAP), false),
                None => collider.settle(p, SKIN_GAP, SKIN_REACH),
            };
            v.position = p.to_array();
        }
        (cap, Some(groom::from_guides(&hair, &guides, cover.as_ref(), hooded)))
    } else {
        (generate(&hair, Some(&collider)), None)
    };
    let mut stats = Stats {
        cards: cards.cards,
        triangles: cards.indices.len() / 3,
        strands: groom.as_ref().map_or(0, Groom::strand_count),
        warnings: cards.warnings,
    };
    if stats.cards > MAX_CARDS {
        stats.warnings.push(format!("hair: {} cards; more than {MAX_CARDS} is costly to draw", stats.cards));
    }

    // One strand texture region per distinct colour pair.
    let palettes = cards::palettes(&hair);
    let regions: Vec<Region> = palettes.iter().map(|&(root, tip)| strand_region(&hair, root, tip)).collect();

    // Centres of rotation over the cards themselves: a lock whose tip follows a secondary bone
    // bends about where its blend happens rather than collapsing (linear blending) or bulging.
    let mut vertices = cards.vertices;
    comb(&mut vertices, GROOM_RADIUS);
    let positions: Vec<V3> = vertices.iter().map(|v| V3::from(v.position)).collect();
    let weights: Vec<Vec<(u8, f32)>> = vertices
        .iter()
        .map(|v| (0..4).filter(|&k| v.weights[k] > 0).map(|k| (v.joints[k], v.weights[k] as f32 / 255.0)).collect())
        .collect();
    let triangles = cards.indices.as_chunks::<3>().0.to_vec();
    for (v, c) in vertices.iter_mut().zip(crate::deform::centres_of_rotation(&positions, &weights, &triangles)) {
        v.centre = c.to_array();
    }
    Baked {
        groom,
        vertices,
        indices: cards.indices,
        vertex_regions: cards.regions.iter().map(|&r| r as u32).collect(),
        regions,
        stats,
    }
}

/// How far off the skin roots and the cap sit, and from how far they are drawn onto it (metres).
const SKIN_GAP: f32 = 0.0003;
const SKIN_REACH: f32 = 0.05;

/// Move a lock's root onto the skin under it, and the start of the lock with it (fading over its
/// first couple of centimetres): hair grows from the skull, and the scalp's ellipsoid stands well
/// off it at the temples (roots on it would float, a hard edge in the air).
fn root_on_skin(points: &mut [V3], collider: &Collider) {
    let Some(&root) = points.first() else { return };
    let shift = collider.settle(root, SKIN_GAP, SKIN_REACH) - root;
    if shift.length() < 1e-6 {
        return;
    }
    let mut run = 0.0;
    for j in 0..points.len() {
        if j > 0 {
            run += (points[j] - points[j - 1]).length();
        }
        let k = 1.0 - integra_math::ease::smoothstep(0.0, 0.025, run);
        points[j] += shift * k;
    }
}

/// `p` moved out of the surface `distance` describes (signed, negative inside) until `gap` above
/// it, along its gradient.
fn rest_on(distance: &dyn Fn(V3) -> f32, p: V3, gap: f32) -> V3 {
    let d = distance(p);
    if d >= gap {
        return p;
    }
    let h = 0.001;
    let g = V3::new(
        distance(p + V3::X * h) - distance(p - V3::X * h),
        distance(p + V3::Y * h) - distance(p - V3::Y * h),
        distance(p + V3::Z * h) - distance(p - V3::Z * h),
    );
    if g.length() < 1e-9 { p } else { p + g.normalize() * (gap - d) }
}

/// How far (metres) strand directions are averaged over by [`comb`].
const GROOM_RADIUS: f32 = 0.045;

/// Comb the strands: every card vertex's strand direction (its tangent) becomes the weighted
/// average of the directions around it within `radius`. Highlights run across strands, so where
/// neighbouring cards point a little differently each would catch the light on its own and the
/// hair reads as a patchwork of strips; combed, the highlight runs across the head as one band
/// (what a groom's smooth flow gives real-time hair cards), while the strand texture still breaks
/// it into strands. Tails and partings keep their own direction: only directions within 60° of
/// each other are averaged.
fn comb(vertices: &mut [Vertex], radius: f32) {
    use std::collections::HashMap;
    let key = |p: V3| ((p.x / radius).floor() as i32, (p.y / radius).floor() as i32, (p.z / radius).floor() as i32);
    let mut grid: HashMap<(i32, i32, i32), Vec<usize>> = HashMap::new();
    for (i, v) in vertices.iter().enumerate() {
        grid.entry(key(V3::from(v.position))).or_default().push(i);
    }
    let tangent = |v: &Vertex| V3::new(v.tangent[0], v.tangent[1], v.tangent[2]);
    let combed: Vec<V3> = vertices
        .iter()
        .map(|v| {
            let p = V3::from(v.position);
            let own = tangent(v);
            let (x, y, z) = key(p);
            let mut sum = V3::ZERO;
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        for &j in grid.get(&(x + dx, y + dy, z + dz)).map_or(&[][..], |l| l.as_slice()) {
                            let other = tangent(&vertices[j]);
                            let d = (V3::from(vertices[j].position) - p).length();
                            let alike = own.dot(other);
                            if d < radius && alike > 0.5 {
                                let w = (1.0 - d / radius).powi(2) * alike;
                                sum += other * w;
                            }
                        }
                    }
                }
            }
            if sum.length() > 1e-6 { sum.normalize() } else { own }
        })
        .collect();
    for (v, t) in vertices.iter_mut().zip(combed) {
        v.tangent[0] = t.x;
        v.tangent[1] = t.y;
        v.tangent[2] = t.z;
    }
}

/// Grow the scalp until the head's surface inside the hairline (vertices skinned to the hair's
/// bone) is inside it, plus a few millimetres, so cards never cut into the skull.
fn fit_scalp(hair: &Hair, head: &[Vertex]) -> Scalp {
    let s = hair.scalp;
    let mut norms = Vec::new();
    for v in head {
        let bound = v.joints.iter().zip(&v.weights).any(|(&j, &w)| j as usize == hair.bone && w > 128);
        if !bound {
            continue;
        }
        let q = (V3::from(v.position) - s.c).div_elem(s.r);
        if q.length() < 1e-6 || q.normalize().y.asin() < s.hairline_elevation(q.normalize()) - 0.05 {
            continue;
        }
        norms.push(q.length());
    }
    // The 98th percentile, not the maximum: ears poking out may show through the hair.
    norms.sort_by(f32::total_cmp);
    let grow = norms.get(norms.len() * 98 / 100).copied().unwrap_or(1.0).max(1.0);
    let margin = 0.003;
    Scalp { r: s.r * grow.min(1.35) + V3::splat(margin), ..s }
}

impl Scalp {
    /// The hairline's elevation (radians) in the direction `d` (from the centre).
    pub fn hairline_elevation(&self, d: V3) -> f32 {
        let az = d.x.atan2(d.z).abs() / std::f32::consts::FRAC_PI_2; // 0 front, 1 side, 2 back
        let [front, side, back] = self.hairline;
        let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
        if az <= 1.0 { front + (side - front) * smooth(az) } else { side + (back - side) * smooth((az - 1.0).min(1.0)) }
    }

    /// Point on the surface in (unit) direction `d` from the centre.
    pub fn point(&self, d: V3) -> V3 {
        self.c + self.r.mul_elem(d)
    }

    /// 1 on the surface, below inside.
    pub fn norm(&self, p: V3) -> f32 {
        (p - self.c).div_elem(self.r).length()
    }

    /// Outward normal of the ellipsoid shell through `p`.
    pub fn normal(&self, p: V3) -> V3 {
        let q = (p - self.c).div_elem(self.r).div_elem(self.r);
        if q.length() < 1e-9 { V3::Y } else { q.normalize() }
    }

    /// `p` moved out (radially) onto the shell `shell` × the scalp, if inside it.
    pub fn push_out(&self, p: V3, shell: f32) -> V3 {
        let n = self.norm(p);
        if n < shell && n > 1e-6 { self.c + (p - self.c) * (shell / n) } else { p }
    }
}
