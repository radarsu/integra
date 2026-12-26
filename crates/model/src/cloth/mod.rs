//! Cloth: a recipe's `cloth` section, loose garment pieces (sleeves, hakama legs, skirts and
//! aprons, coat tails, capes, sash and belt tails, scarf ends, headband tails) generated as
//! panels of particles at bake and simulated at run time.
//!
//! ```text
//! cloth spec ──resolve──► Piece (tube | strip, in model space)
//!   ──bake──► particles (pins skinned to the body under them) + constraints
//!          ├► colliders: body capsules + gear (parts flagged `collider`), the few each particle meets
//!          └► render vertices (outer and inner side, flag CLOTH) ──► detail charts like any surface
//! ClothState::step(pose, transform, dt) ──► XPBD at a fixed substep ──► ClothState::write (posed vertices)
//! ```
//!
//! **Baked** ([`Cloth`], on [`crate::Baked::cloth`]): each piece is a grid of particles about
//! `spacing` apart. Particles within `pin` metres of a piece's attached edge are **pins**: they
//! are skinned like the body surface nearest them (its bone weights and centre of rotation, on the
//! piece's bone line), so a sleeve's shoulder seam or a hakama's waistband moves with the body.
//! Every other particle is simulated, held by **distance constraints** (structure, shear across
//! each quad, bending as skip-one distances), a **long-range attachment** to the pin above it
//! (never further from it than along the cloth at rest, so long pieces do not sag and stretch
//! however few iterations run), a **reach** (it never strays further from where
//! skinning alone would put it than `reach` times its distance from the pins, which keeps any
//! motion from tearing it off) and **collisions**, inflated by the cloth's `thickness`, with:
//!
//! - **body capsules** derived from the skeleton and the body (one per bone segment, sized from
//!   the surface skinned to it, gear left out): rough, so a particle never gets one it starts
//!   inside of (the author's rest shape wins);
//! - **gear**: recipe parts flagged `"collider": true` (swords, scabbards, gourds, pouches,
//!   plates), each its own shape riding its bone rigidly ([`ColliderShape`]: a capsule for
//!   spheres, capsules and long cylinders; an oriented, rounded box for boxes and discs; an
//!   ellipsoid). Exact shapes, so a particle starting inside a solid one is a recipe error
//!   (reported; it ignores that collider). A **thin** box (a blade, a plate: its thinnest side at
//!   most a quarter of the next) is two-sided: cloth keeps to the side it is on. Each particle
//!   bakes the side of every thin box it can meet, walking down its column from the pins, so a
//!   piece that passes through a blade at rest keeps to the side its pins are on past the crossing
//!   (also reported); while simulated, a particle over the box (within its outline) is always put
//!   back on its side, however far through a fast frame carried it, and only off the outline (past
//!   an edge or the tip) may it change sides. Cloth sandwiched between body and blade stays there.
//!
//! Each particle keeps the colliders it can meet as the body moves (up to four body capsules and
//! four pieces of gear, gear resolved last). Render vertices are the particles twice, an outer side and an inner side
//! `thickness` behind it with reversed triangles, so sleeves and skirts show their lining; they are
//! ordinary [`Vertex`]es (flag [`CLOTH`]) at the end of the model's vertices and their triangles
//! at the end of its indices, skinned like the body when nothing simulates them.
//!
//! **Simulated** ([`ClothState`], one per drawn instance): world space, so walking, turning and
//! jumping move the pins and the cloth trails behind them; a fixed substep ([`SUBSTEP`]) with
//! one constraint pass each (small-step XPBD; collisions last, so they win), pins and colliders
//! interpolated across the frame (gear by position and rotation);
//! gravity, aerodynamic drag against the air (normal to the cloth, so it billows) with wind,
//! damping. A teleport (or the first step) puts every particle where skinning puts it, on its
//! baked side of every thin box. Each frame
//! [`ClothState::write`] makes the posed cloth vertices (model space; normals and tangents
//! recomputed, so normal-mapped detail keeps working), which the renderer draws instead of
//! skinning them. Presentation only: nothing here touches the simulation of the game.

mod build;
mod normals;
mod sim;

use serde::Deserialize;

use crate::math::{Quat, V3};

pub(crate) use build::{build, finish, part_shape};
pub use sim::{ClothState, SUBSTEP, Stats};

/// Bit of [`crate::Vertex::material`]: a cloth vertex. With the renderer's per-instance cloth
/// vertices it is already posed (model space) and is not skinned again.
pub const CLOTH: u32 = 1 << 19;
/// The most particles one model's cloth may have.
pub const MAX_PARTICLES: usize = 4000;
/// The most colliders a model's cloth has: body capsules and gear.
pub const MAX_COLLIDERS: usize = 64;
/// The most body capsules derived for a model (the rest of [`MAX_COLLIDERS`] is for gear).
pub const MAX_BODY_COLLIDERS: usize = 32;
/// Colliders one particle can meet ([`Particle::colliders`]).
pub const SLOTS: usize = 8;
/// Of a particle's [`SLOTS`], the most body capsules (the rest are gear).
pub const BODY_SLOTS: usize = 4;

// ---- the file format ----------------------------------------------------------------------------

/// One entry of a recipe's `cloth`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PieceSpec {
    pub name: String,
    /// The bone it hangs from: points are offsets from its joint, and its pins take the weights
    /// of the body on this bone's line (its ancestors and descendants).
    pub bone: String,
    pub material: String,
    pub shape: PanelSpec,
    /// Also add the piece mirrored to the other side (bone `.l` ↔ `.r`, x negated).
    #[serde(default)]
    pub mirror: bool,
    /// Particle spacing, metres (default 0.04): the simulation's resolution and cost.
    #[serde(default)]
    pub spacing: Option<f32>,
    /// Metres from the attached edge that are pinned to the body (default: the first row only).
    #[serde(default)]
    pub pin: Option<f32>,
    /// Stretch stiffness 0..1 (default 1: barely stretches).
    #[serde(default)]
    pub stiffness: Option<f32>,
    /// Shear stiffness 0..1 (default 0.5).
    #[serde(default)]
    pub shear: Option<f32>,
    /// Bending stiffness 0..1 (default 0.15: silk ≈ 0.02, canvas ≈ 0.3, leather ≈ 0.6).
    #[serde(default)]
    pub bend: Option<f32>,
    /// Air drag 0..1 (default 0.5): how much it billows and trails.
    #[serde(default)]
    pub drag: Option<f32>,
    /// Areal density, kg/m² (default 0.25: cotton ≈ 0.15, canvas ≈ 0.35, leather ≈ 0.8). Heavier
    /// cloth is pushed less by air.
    #[serde(default)]
    pub mass: Option<f32>,
    /// Metres (default 0.004): the gap between its two sides and its distance from colliders.
    #[serde(default)]
    pub thickness: Option<f32>,
    /// How far a particle may stray from where skinning alone would put it, as a share of its
    /// distance from the pins (default 0.6; 0 makes it rigid).
    #[serde(default)]
    pub reach: Option<f32>,
    /// Velocity damping per second (default 1.5).
    #[serde(default)]
    pub damping: Option<f32>,
    /// Gravity scale (default 1).
    #[serde(default)]
    pub gravity: Option<f32>,
    #[serde(default)]
    #[allow(dead_code)]
    pub note: Option<String>,
}

/// A piece's rest shape.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PanelSpec {
    /// A tube (or part of one) of rings around the line `a` → `b`, attached at `a`: a sleeve, a
    /// trouser leg, a skirt (around the hips), an apron or coat tails (`arc`).
    Tube {
        a: crate::recipe::Point,
        b: crate::recipe::Point,
        /// Radius at `a`: one value, or `[side, front]` for an ellipse.
        r: Radius,
        /// Radius at `b` (default `r`): a flare.
        #[serde(default)]
        rb: Option<Radius>,
        /// Degrees around the axis to cover, `[from, to]`, 0 at the front, 90 at the model's left
        /// (default the whole way round, closed). `[120, 240]` is a back panel.
        #[serde(default)]
        arc: Option<[f32; 2]>,
        /// Where the tube's front is (default `[0, 0, 1]`), made square to its axis.
        #[serde(default)]
        facing: Option<V3>,
    },
    /// A ribbon along a curve, attached at its first point: sash and belt tails, scarf ends,
    /// headband tails, a tabard.
    Strip {
        along: Vec<crate::recipe::Point>,
        width: f32,
        /// Width at the end (default `width`).
        #[serde(default)]
        width_end: Option<f32>,
        /// The side its face shows (default `[0, 0, 1]`).
        #[serde(default)]
        facing: Option<V3>,
    },
}

/// A radius: one value, or `[side, front]`.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(untagged)]
pub enum Radius {
    Round(f32),
    Ellipse([f32; 2]),
}

impl Radius {
    pub fn pair(self) -> [f32; 2] {
        match self {
            Radius::Round(r) => [r, r],
            Radius::Ellipse(r) => r,
        }
    }
}

// ---- resolved -----------------------------------------------------------------------------------

/// A cloth piece resolved: points in model space.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub name: String,
    pub bone: usize,
    pub material: u8,
    pub panel: Panel,
    pub spacing: f32,
    pub pin: f32,
    pub params: Params,
    /// The recipe file that defined it.
    pub file: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Panel {
    Tube {
        a: V3,
        b: V3,
        r: [f32; 2],
        rb: [f32; 2],
        /// Radians, `[from, to]`; `None`: closed.
        arc: Option<[f32; 2]>,
        facing: V3,
    },
    Strip {
        along: Vec<V3>,
        width: f32,
        width_end: f32,
        facing: V3,
    },
}

/// How a piece behaves (see [`PieceSpec`] for each).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub stiffness: f32,
    pub shear: f32,
    pub bend: f32,
    pub drag: f32,
    pub mass: f32,
    pub thickness: f32,
    pub reach: f32,
    pub damping: f32,
    pub gravity: f32,
}

impl PieceSpec {
    pub(crate) fn params(&self) -> Result<Params, String> {
        let unit = |what: &str, v: Option<f32>, default: f32| {
            let v = v.unwrap_or(default);
            if (0.0..=1.0).contains(&v) { Ok(v) } else { Err(format!("`{what}` must be within 0..1")) }
        };
        let non_negative = |what: &str, v: Option<f32>, default: f32| {
            let v = v.unwrap_or(default);
            if v >= 0.0 && v.is_finite() { Ok(v) } else { Err(format!("`{what}` must be >= 0")) }
        };
        let mass = non_negative("mass", self.mass, 0.25)?;
        if mass < 0.01 {
            return Err("`mass` must be at least 0.01 kg/m²".into());
        }
        Ok(Params {
            stiffness: unit("stiffness", self.stiffness, 1.0)?,
            shear: unit("shear", self.shear, 0.5)?,
            bend: unit("bend", self.bend, 0.15)?,
            drag: unit("drag", self.drag, 0.5)?,
            mass,
            thickness: non_negative("thickness", self.thickness, 0.004)?.min(0.05),
            reach: non_negative("reach", self.reach, 0.6)?,
            damping: non_negative("damping", self.damping, 1.5)?,
            gravity: non_negative("gravity", self.gravity, 1.0)?,
        })
    }
}

// ---- baked --------------------------------------------------------------------------------------

/// A model's cloth, baked: what [`ClothState`] simulates and how its render vertices follow.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cloth {
    /// The model's vertices from here on are cloth (one per [`Cloth::render`] entry).
    pub first_vertex: u32,
    /// The model's indices from here on are cloth triangles.
    pub first_index: u32,
    pub particles: Vec<Particle>,
    /// Solved in order (from the pins outwards).
    pub constraints: Vec<Constraint>,
    pub(crate) triangles: Vec<[u32; 3]>,
    /// Derived from the triangles and piece ranges when baked or decoded.
    normal_grids: Vec<normals::Grid>,
    pub pieces: Vec<PieceInfo>,
    pub colliders: Vec<Collider>,
    /// Per cloth vertex (from [`Cloth::first_vertex`]), the particle it shows.
    pub render: Vec<RenderVertex>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    /// Rest position, model space.
    pub rest: V3,
    /// Skinning (like the body under it): bones, weights (/255) and centre of rotation.
    pub joints: [u8; 4],
    pub weights: [u8; 4],
    pub centre: V3,
    /// 0 for pins.
    pub inv_mass: f32,
    /// How far it may stray from its skinned position, metres.
    pub reach: f32,
    /// Long-range attachment: the pin it hangs from (down its column) and how far along the
    /// cloth that is at rest; it never gets further from that pin than this (itself for a pin).
    pub anchor: u32,
    pub anchor_length: f32,
    /// A neighbour that, with the normal, frames its tangents: the direction to it is the
    /// particle's local x (times `frame_sign`).
    pub frame: u32,
    pub frame_sign: f32,
    pub piece: u16,
    /// The colliders it can meet (indices into [`Cloth::colliders`]): body capsules nearest
    /// first, then gear nearest first; [`NONE`] past the last.
    pub colliders: [u8; SLOTS],
    /// Bit `k`: at rest it is on the negative side (local −z) of the thin box in slot `k`.
    pub sides: u8,
}

/// No collider in [`Particle::colliders`].
pub const NONE: u8 = u8::MAX;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constraint {
    pub a: u32,
    pub b: u32,
    pub rest: f32,
    /// 0..1: share of the error corrected per substep.
    pub stiffness: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PieceInfo {
    pub name: String,
    /// Its particles: `start..end`.
    pub start: u32,
    pub end: u32,
    pub params: Params,
}

/// A shape on a bone that cloth cannot pass, rigid with it (rest pose, model space).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Collider {
    pub bone: u8,
    /// Gear: a recipe part flagged `collider` (else a capsule derived from the body).
    pub gear: bool,
    pub shape: ColliderShape,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColliderShape {
    /// A capsule from `a` to `b`, its radius going from `ra` to `rb` along it (a sphere when
    /// `a == b`).
    Capsule { a: V3, b: V3, ra: f32, rb: f32 },
    /// A box with rounded edges: its centre, its axes (`rotation` takes the box's own axes to
    /// model space; its z is its thinnest side), the half extents of its core and the radius
    /// rounding it (its outer half extents are `core + round`).
    Box { c: V3, rotation: Quat, core: V3, round: f32 },
    /// An ellipsoid: centre, axes (as for a box), radii.
    Ellipsoid { c: V3, rotation: Quat, r: V3 },
}

impl ColliderShape {
    /// A box at most a quarter as thick (z) as it is wide: cloth keeps to its side of it.
    pub fn thin(&self) -> bool {
        match *self {
            ColliderShape::Box { core, round, .. } => (core.z + round) * 4.0 <= core.x.min(core.y) + round,
            _ => false,
        }
    }

    /// Signed distance from its surface (negative inside), metres.
    pub fn distance(&self, p: V3) -> f32 {
        match *self {
            ColliderShape::Capsule { a, b, ra, rb } => {
                let (d, t) = build::segment_distance(p, a, b);
                d - (ra + (rb - ra) * t)
            }
            ColliderShape::Box { c, rotation, core, round } => {
                let q = rotation.conjugate().rotate(p - c).abs() - core;
                q.max(V3::ZERO).length() + q.max_element().min(0.0) - round
            }
            ColliderShape::Ellipsoid { c, rotation, r } => {
                let q = rotation.conjugate().rotate(p - c);
                let k0 = q.div_elem(r).length();
                let k1 = q.div_elem(r.mul_elem(r)).length();
                if k1 < 1e-9 { -r.x.min(r.y).min(r.z) } else { k0 * (k0 - 1.0) / k1 }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderVertex {
    pub particle: u32,
    /// The inner side (behind the particle by the piece's thickness, normal reversed).
    pub inner: bool,
    /// The vertex's tangent in its particle's frame (x along the frame neighbour, z the normal).
    pub tangent: [f32; 3],
}

impl Cloth {
    /// Cloth nothing here moves, from `first_vertex` and `first_index` on: whoever draws the model
    /// writes its vertices each frame ([`crate::rope`]). One pin stands for it.
    pub fn unsimulated(first_vertex: u32, first_index: u32) -> Cloth {
        let pin = Particle {
            rest: V3::ZERO,
            joints: [0; 4],
            weights: [255, 0, 0, 0],
            centre: V3::ZERO,
            inv_mass: 0.0,
            reach: 0.0,
            anchor: 0,
            anchor_length: 0.0,
            frame: 0,
            frame_sign: 1.0,
            piece: 0,
            colliders: [NONE; SLOTS],
            sides: 0,
        };
        Cloth { first_vertex, first_index, particles: vec![pin], ..Cloth::default() }
    }

    /// The simulated surface (outer side, outward winding).
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    pub(crate) fn prepare_normals(&mut self) {
        self.normal_grids = normals::prepare(self.particles.len(), &self.pieces, &self.triangles).unwrap_or_default();
    }

    pub fn is_empty(&self) -> bool {
        self.particles.is_empty()
    }

    /// Pinned particles.
    pub fn pins(&self) -> usize {
        self.particles.iter().filter(|p| p.inv_mass == 0.0).count()
    }
}
