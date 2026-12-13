//! Presentation: what a town looks like beyond what its rules need. Planning
//! ([`crate::Settlement::plan`]) makes only rules data (pieces, storeys, doors, stairs,
//! windows, anchors), on the server and on every client, under the simulation's float rules.
//! Everything that is only drawn (a window's screens, a door's frame and curtain, the steps
//! inside a stair, a railing's bars, rafters, furniture's detail, crops, ornaments) is made by
//! **dressing** a building: only clients and tools do it, lazily, building by building, with any
//! float math they like. Dressing never changes a piece and never feeds
//! [`crate::Settlement::fingerprint`].
//!
//! - **Hooks.** While a style builds a building, it leaves [`Hook`]s for its presentation: each a
//!   [`Dress`] holding what it needs to know about the rules geometry it decorates (the pieces it
//!   goes with, by their index within the building; a window's index; the frame of a flight of
//!   stairs). A hook is either a named type (a style's own, or the engine's [`crate::forms::Steps`],
//!   which a pass can find with [`Hook::get`] and dress otherwise) or a closure.
//! - **Dressing.** [`crate::Settlement::dress`] runs a style's [`crate::Style::dress`] for each
//!   building asked for with a [`Dresser`]: by default its hooks, in the order they were left.
//!   What it makes ([`Dressed`]) is decor ([`crate::Decor`]: each with the piece it goes with,
//!   so it is drawn as long as that piece stands) and each window's sashes ([`Dressed::sashes`]).
//! - **Seeded per building.** What a pass draws at random it draws from
//!   [`Dresser::random`], seeded by the building's `stable` key, so every client dresses the
//!   same village.
//! - **Proud.** Decor that is not soft lies within [`crate::PROUD`] of its building's pieces:
//!   a body never walks through what it sees.
//! - **Settled.** Nothing dressed z-fights: what [`crate::Settlement::dress`] hands back has
//!   every drawn face that shared a plane with another set back a few millimetres
//!   ([`crate::draw::fights`]), so a style lays decor flush or overlapping as it likes and never
//!   keeps faces apart by hand. Kits and detail meshes are not settled.
//! - **Kits and detail meshes.** Beyond decor's boxes, beams and tubes, a pass places **kits**
//!   ([`Dresser::kit`]: a named part of `data/kits/`, built by `integra-detail` from its
//!   generators, instanced by a client, its level of detail by distance), resolved by the
//!   *role* a style names (a lantern, a ridge's end) through the town recipe's `"kits"`, and
//!   one-off **detail meshes** ([`Dresser::detail`]: levels of a mesh a pass generated itself,
//!   [`Lods`]). Either may draw *instead of* pieces of its building (`covers`: they still
//!   collide, they are only not drawn while it is, [`Dressed::covers`]); either lies within
//!   `PROUD` of the building's pieces unless soft, as decor does.

use std::any::Any;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use integra_kernel::Random;
use integra_math::hash::Fnv64;
use integra_terrain::num::derive;

use integra_terrain::Land;

use crate::draw::MeshVertex;
use crate::dressing::{Emitter, Lit, Marked, Prop};
use crate::forms::{Frame, Plot};
use crate::{Decor, Hull, Piece, Settlement, Shape};

/// A building's presentation, left by its style while it builds (see the module docs). A
/// closure `Fn(&mut Dresser)` is one.
pub trait Dress: Any + Send + Sync {
    /// Add what it draws to `d`'s building.
    fn dress(&self, d: &mut Dresser);
}

impl<F> Dress for F
where
    F: Fn(&mut Dresser) + Send + Sync + 'static,
{
    fn dress(&self, d: &mut Dresser) {
        self(d)
    }
}

/// A [`Dress`] a building was left with.
#[derive(Clone)]
pub struct Hook(Arc<dyn Dress>);

impl Hook {
    pub fn new(dress: impl Dress) -> Hook {
        Hook(Arc::new(dress))
    }

    pub fn dress(&self, d: &mut Dresser) {
        self.0.dress(d);
    }

    /// The hook as a `T`, if it is one: how a pass finds the hooks it dresses its own way.
    pub fn get<T: Dress>(&self) -> Option<&T> {
        (self.0.as_ref() as &dyn Any).downcast_ref::<T>()
    }
}

impl fmt::Debug for Hook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Hook")
    }
}

/// The same hook (one cloned from it); what it holds is not compared.
impl PartialEq for Hook {
    fn eq(&self, other: &Hook) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// A triangle mesh in the town's own vertex format ([`MeshVertex`]: a material and where each
/// point is on its face, so a renderer dresses it as it does a piece), triangles wound
/// counter-clockwise seen from outside.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<MeshVertex>,
    pub indices: Vec<u32>,
}

impl Mesh {
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// Add `other`'s triangles.
    pub fn append(&mut self, other: &Mesh) {
        let base = self.vertices.len() as u32;
        self.vertices.extend_from_slice(&other.vertices);
        self.indices.extend(other.indices.iter().map(|i| i + base));
    }

    /// The mesh moved by `place`.
    pub fn placed(&self, place: &Placement) -> Mesh {
        let vertices = self
            .vertices
            .iter()
            .map(|v| MeshVertex { position: place.point(v.position), normal: place.dir(v.normal), ..*v })
            .collect();
        Mesh { vertices, indices: self.indices.clone() }
    }

    /// The extent of its vertices: `(min, max)` (all zero for none).
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        if self.vertices.is_empty() {
            return ([0.0; 3], [0.0; 3]);
        }
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for v in &self.vertices {
            for k in 0..3 {
                lo[k] = lo[k].min(v.position[k]);
                hi[k] = hi[k].max(v.position[k]);
            }
        }
        (lo, hi)
    }
}

/// A mesh at three levels of detail: near, mid and far (the far keeps the near's silhouette).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lods(pub [Mesh; 3]);

impl Lods {
    /// The level to draw at `distance` metres, given the distances `until` which the near and the
    /// mid levels are drawn.
    pub fn level(until: [f32; 2], distance: f32) -> usize {
        if distance < until[0] {
            0
        } else if distance < until[1] {
            1
        } else {
            2
        }
    }
}

/// Where a kit or a mesh is put: turned `yaw` radians about up (+Z towards +X, as a building's
/// quarter turns), scaled `scale` times, then moved to `at`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub at: [f32; 3],
    pub yaw: f32,
    pub scale: f32,
}

impl Placement {
    /// At `at`, unturned, its own size.
    pub fn at(at: [f32; 3]) -> Placement {
        Placement { at, yaw: 0.0, scale: 1.0 }
    }

    pub fn turned(self, yaw: f32) -> Placement {
        Placement { yaw: self.yaw + yaw, ..self }
    }

    pub fn scaled(self, scale: f32) -> Placement {
        Placement { scale: self.scale * scale, ..self }
    }

    /// A point of what is placed, where it ends up.
    pub fn point(&self, p: [f32; 3]) -> [f32; 3] {
        let d = self.dir(p);
        [self.at[0] + d[0] * self.scale, self.at[1] + d[1] * self.scale, self.at[2] + d[2] * self.scale]
    }

    /// A direction of what is placed, turned (not scaled).
    pub fn dir(&self, d: [f32; 3]) -> [f32; 3] {
        let (s, c) = self.yaw.sin_cos();
        [d[0] * c + d[2] * s, d[1], -d[0] * s + d[2] * c]
    }

    /// Mesh space to world, column-major (what a renderer's instance takes).
    pub fn matrix(&self) -> [[f32; 4]; 4] {
        let (s, c) = self.yaw.sin_cos();
        let k = self.scale;
        [
            [c * k, 0.0, -s * k, 0.0],
            [0.0, k, 0.0, 0.0],
            [s * k, 0.0, c * k, 0.0],
            [self.at[0], self.at[1], self.at[2], 1.0],
        ]
    }
}

/// A kit placed by a building's presentation ([`Dresser::kit`]).
#[derive(Clone, Debug, PartialEq)]
pub struct KitUse {
    /// The kit, by its key under the game's kits (`"wood/stone-lantern"`: what the town recipe's
    /// `"kits"` names for the role asked for).
    pub kit: Arc<str>,
    /// In the world.
    pub place: Placement,
    /// Material slots of the kit bound to town materials (indices into the recipe's materials)
    /// by its placer; the others are drawn in the town's materials of their names
    /// ([`KitUse::material`]).
    pub slots: Vec<(Arc<str>, u16)>,
    /// The piece (index into the town's pieces) it goes with, [`Decor::ALWAYS`] for none.
    pub piece: u32,
    /// Walked through as a whole (set dressing, [`crate::dressing`]): not held to
    /// [`crate::PROUD`]; else only its parts that are soft are.
    pub soft: bool,
}

impl KitUse {
    /// The town material (index into the recipe's materials) the kit's slot `slot` is drawn in:
    /// the one its placer bound it to, else the town's material of the slot's own name.
    pub fn material(&self, town: &Settlement, slot: &str) -> Option<u16> {
        self.slots
            .iter()
            .find(|(s, _)| &**s == slot)
            .map(|(_, m)| *m)
            .or_else(|| town.recipe.material(slot).map(|m| m as u16))
    }
}

/// A one-off detail mesh placed by a building's presentation ([`Dresser::detail`]), in the
/// world.
#[derive(Clone, Debug, PartialEq)]
pub struct Detail {
    pub lods: Arc<Lods>,
    /// The distances up to which its near and mid levels are drawn, metres.
    pub until: [f32; 2],
    /// The piece (index into the town's pieces) it goes with, [`Decor::ALWAYS`] for none.
    pub piece: u32,
    /// Walked through (rope, cloth, foliage): not held to [`crate::PROUD`].
    pub soft: bool,
}

/// What of a building's presentation goes with a building: ranges of [`Dressed`]'s lists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parts {
    pub kits: Range<u32>,
    pub details: Range<u32>,
}

/// Some buildings, dressed: their decor, kits and detail meshes, building after building, and
/// their windows' sashes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dressed {
    pub decor: Vec<Decor>,
    /// Each building dressed (an index into the town's buildings) and its decor (a range of
    /// [`Dressed::decor`]), in the order asked for.
    pub buildings: Vec<(u32, Range<u32>)>,
    /// Each window of theirs with sashes (an index into the town's windows) and the box decor of
    /// its two sashes, the one on its left (seen from outside) and the one on its right (ranges of
    /// [`Dressed::decor`]: frames, bars and panes): what slides open while a body passes
    /// ([`crate::draw::open_window`]). A window with sashes is drawn open through its wall
    /// ([`crate::draw::mesh`]).
    pub sashes: Vec<(u32, [Range<u32>; 2])>,
    pub kits: Vec<KitUse>,
    pub details: Vec<Detail>,
    /// Per building dressed, as [`Dressed::buildings`]: its kits and detail meshes.
    pub parts: Vec<Parts>,
    /// Pieces (indices into the town's pieces) a kit or a detail mesh draws instead of, sorted:
    /// not drawn while it is.
    pub covered: Vec<u32>,
    /// Pieces (indices into the town's pieces, sorted) drawn with another hull than their own:
    /// a face set back where it would z-fight ([`crate::draw::fights`]). Drawing only: the piece
    /// keeps its own.
    pub drawn: Vec<(u32, Hull)>,
    /// What the set dressing ([`crate::dressing`]) gives off: smoke, motes, leaves, fireflies.
    pub emitters: Vec<Emitter>,
    /// Lamps the set dressing hangs (what glows in its kits): each its centre and size, as
    /// [`crate::draw::lamps`] gives a lamp's, and its flame.
    pub lights: Vec<Lit>,
    /// Decals the set dressing leaves: dirt at a wall's foot, the wet band of a shore.
    pub marks: Vec<Marked>,
    /// Every spot the set dressing dressed: what measures of it count.
    pub props: Vec<Prop>,
}

impl Dressed {
    /// Building `building`'s rooms' furniture of decor ([`Decor::furnishing`]: cushions, bedding)
    /// cleared away, as a game clears away the furniture of a room (its fixtures it hides as it
    /// hides any piece).
    pub fn clear_furnishings(&mut self, building: u32) {
        let Some((_, r)) = self.buildings.iter().find(|(b, _)| *b == building) else { return };
        for d in &mut self.decor[r.start as usize..r.end as usize] {
            d.cleared |= d.furnishing;
        }
    }

    /// The decor of the `k`th building dressed.
    pub fn decor_of(&self, k: usize) -> &[Decor] {
        let r = &self.buildings[k].1;
        &self.decor[r.start as usize..r.end as usize]
    }

    /// The kits of the `k`th building dressed.
    pub fn kits_of(&self, k: usize) -> &[KitUse] {
        let r = &self.parts[k].kits;
        &self.kits[r.start as usize..r.end as usize]
    }

    /// The detail meshes of the `k`th building dressed.
    pub fn details_of(&self, k: usize) -> &[Detail] {
        let r = &self.parts[k].details;
        &self.details[r.start as usize..r.end as usize]
    }

    /// Whether piece `p` (an index into the town's pieces) is drawn by a kit or a detail mesh
    /// instead of itself.
    pub fn covers(&self, p: u32) -> bool {
        self.covered.binary_search(&p).is_ok()
    }

    /// The hull piece `p` (an index into the town's pieces) is drawn with: its own, unless
    /// [`Dressed::drawn`] gives it another.
    pub fn hull<'a>(&'a self, town: &'a Settlement, p: u32) -> &'a Hull {
        match self.drawn.binary_search_by_key(&p, |(q, _)| *q) {
            Ok(at) => &self.drawn[at].1,
            Err(_) => &town.pieces[p as usize].hull,
        }
    }

    /// The decor of window `window`'s left and right sashes, if it is one of these buildings' and
    /// has them.
    pub fn sashes(&self, window: u32) -> Option<[&[Decor]; 2]> {
        let (_, [a, b]) = self.sashes.iter().find(|(w, _)| *w == window)?;
        Some([&self.decor[a.start as usize..a.end as usize], &self.decor[b.start as usize..b.end as usize]])
    }
}

/// A box of a window's sash in the building's frame and its material (a frame's timber, a bar, a
/// pane of glass): `(lo, hi, material)` ([`Dresser::sashes`]).
pub type SashPart = ([f32; 3], [f32; 3], u16);

/// Dresses one building: adds its decor in its own frame (x right, y up from its floor, z the
/// way it faces) or the world's, each part of one of its pieces (an index within the building:
/// `u16::MAX` for none) or soft. Reads the rules town as it stands planned.
pub struct Dresser<'t> {
    pub town: &'t Settlement,
    /// The land it stands on (as planned: graded), where what stands on the ground stands.
    pub land: &'t Land,
    pub building: u32,
    pub frame: Frame,
    /// Its first piece (an index into the town's pieces).
    first: u32,
    pub(crate) out: &'t mut Dressed,
}

impl<'t> Dresser<'t> {
    pub(crate) fn new(town: &'t Settlement, land: &'t Land, building: u32, out: &'t mut Dressed) -> Dresser<'t> {
        let b = &town.buildings[building as usize];
        Dresser {
            town,
            land,
            building,
            frame: Frame { origin: b.origin, facing: b.facing },
            first: b.pieces.start,
            out,
        }
    }

    /// The plot the building was built on (none for a bridge or a furnishing).
    pub fn plot(&self) -> Option<&'t Plot> {
        self.town.buildings[self.building as usize].plot.as_ref()
    }

    /// Run the building's hooks, in the order its style left them: what [`crate::Style::dress`]
    /// does unless a style dresses otherwise.
    pub fn hooks(&mut self) {
        let town = self.town;
        let range = town.buildings[self.building as usize].hooks.clone();
        for hook in &town.hooks[range.start as usize..range.end as usize] {
            hook.dress(self);
        }
    }

    /// A stream of randomness for `purpose`, the same on every client: seeded by the building's
    /// stable key.
    pub fn random(&self, purpose: &str) -> Random {
        let mut h = Fnv64::default();
        h.write(purpose.as_bytes());
        Random::seeded(derive(self.town.buildings[self.building as usize].stable, h.finish()))
    }

    /// Dress with `f` in another frame (a thing of the building's laid out in its own), then go
    /// back to the building's.
    pub fn in_frame(&mut self, frame: Frame, f: impl FnOnce(&mut Dresser)) {
        let own = std::mem::replace(&mut self.frame, frame);
        f(self);
        self.frame = own;
    }

    /// A piece of this building (an index within it).
    pub fn piece(&self, piece: u16) -> &'t Piece {
        &self.town.pieces[(self.first + piece as u32) as usize]
    }

    /// A piece of this building (an index within it; `u16::MAX`: none) as an index into the
    /// town's pieces ([`Decor::ALWAYS`] for none).
    pub fn global(&self, piece: u16) -> u32 {
        if piece == u16::MAX { Decor::ALWAYS } else { self.first + piece as u32 }
    }

    /// The piece (index within the building) of `pieces` whose top is at local height `y` under
    /// local point `(x, z)`: what a thing standing there lies on.
    pub fn under(&self, pieces: &[u16], x: f32, z: f32, y: f32) -> Option<u16> {
        let w = self.frame.point([x, y, z]);
        pieces
            .iter()
            .copied()
            .find(|&p| self.piece(p).hull.column(w[0], w[2]).is_some_and(|(_, top)| (top - w[1]).abs() < 0.02))
    }

    /// Decor in world coordinates, part of `piece` (`u16::MAX`: of none).
    pub fn decor(&mut self, shape: Shape, material: u16, piece: u16) {
        let piece = self.global(piece);
        self.out.decor.push(Decor { shape, material, piece, soft: false, furnishing: false, cleared: false });
    }

    /// Soft decor (crops) in world coordinates, part of no piece: walked through.
    pub fn soft(&mut self, shape: Shape, material: u16) {
        self.out.decor.push(Decor {
            shape,
            material,
            piece: Decor::ALWAYS,
            soft: true,
            furnishing: false,
            cleared: false,
        });
    }

    /// A soft box in the building's frame (a curtain, a cushion, bedding), walked through, that
    /// goes with `piece` (what it hangs from or lies on).
    pub fn soft_box(&mut self, lo: [f32; 3], hi: [f32; 3], material: u16, piece: u16) {
        self.soft_decor_box(lo, hi, material, piece, false);
    }

    /// A soft box in the building's frame that is a room's furniture (a cushion, bedding), lying
    /// on floor `piece`: cleared away with the room's furniture ([`Decor::furnishing`]).
    pub fn furnishing_box(&mut self, lo: [f32; 3], hi: [f32; 3], material: u16, piece: u16) {
        self.soft_decor_box(lo, hi, material, piece, true);
    }

    fn soft_decor_box(&mut self, lo: [f32; 3], hi: [f32; 3], material: u16, piece: u16, furnishing: bool) {
        let b = self.frame.aabb(lo, hi);
        let piece = self.global(piece);
        self.out.decor.push(Decor {
            shape: Shape::Box { min: b.min.into_array(), max: b.max.into_array() },
            material,
            piece,
            soft: true,
            furnishing,
            cleared: false,
        });
    }

    /// A soft beam between two points of the building's frame (a banner on a round wall).
    pub fn soft_beam(&mut self, a: [f32; 3], b: [f32; 3], width: f32, height: f32, material: u16, piece: u16) {
        let (a, b) = (self.frame.point(a), self.frame.point(b));
        let piece = self.global(piece);
        self.out.decor.push(Decor {
            shape: Shape::Beam { a, b, width, height, mitre: [0.0; 2] },
            material,
            piece,
            soft: true,
            furnishing: false,
            cleared: false,
        });
    }

    /// A decor box in the building's frame.
    pub fn deco_box(&mut self, lo: [f32; 3], hi: [f32; 3], material: u16, piece: u16) {
        let b = self.frame.aabb(lo, hi);
        self.decor(Shape::Box { min: b.min.into_array(), max: b.max.into_array() }, material, piece);
    }

    /// The sashes of window `window` (an index into the town's windows): the boxes of its left
    /// sash and of its right one (seen from outside), each `(lo, hi, material)` in the building's
    /// frame (frames and bars, and their panes in a glass), decor of `piece`. They slide apart
    /// while a body passes through ([`crate::draw::open_window`]), and the window is drawn open
    /// through its wall.
    pub fn sashes(&mut self, window: u32, sashes: [&[SashPart]; 2], piece: u16) {
        let ranges = sashes.map(|parts| {
            let at = self.out.decor.len() as u32;
            for &(lo, hi, material) in parts {
                self.deco_box(lo, hi, material, piece);
            }
            at..self.out.decor.len() as u32
        });
        self.out.sashes.push((window, ranges));
    }

    /// A beam between two points of the building's frame.
    pub fn beam(&mut self, a: [f32; 3], b: [f32; 3], width: f32, height: f32, material: u16, piece: u16) {
        let (a, b) = (self.frame.point(a), self.frame.point(b));
        self.decor(Shape::Beam { a, b, width, height, mitre: [0.0; 2] }, material, piece);
    }

    /// A tube between two points of the building's frame.
    pub fn tube(&mut self, a: [f32; 3], b: [f32; 3], radius: f32, material: u16, piece: u16) {
        let (a, b) = (self.frame.point(a), self.frame.point(b));
        self.decor(Shape::Tube { a, b, radius }, material, piece);
    }

    /// The kit the town dresses `role` with (its recipe's `"kits"`), if it names one.
    pub fn kit_for(&self, role: &str) -> Option<&'t str> {
        self.town.recipe.kits.get(role).map(String::as_str)
    }

    /// Place the kit the town names for `role` ([`Dresser::kit_for`]) at `place` in the
    /// building's frame, its material `slots` bound to town materials (the rest are the town's
    /// materials of the same names, [`KitUse::material`]), part of `piece`,
    /// drawn instead of `covers` (pieces of the building it stands for). Places nothing and
    /// returns false when the town names no kit for the role: the caller draws it otherwise.
    pub fn kit(&mut self, role: &str, place: Placement, slots: &[(&str, u16)], piece: u16, covers: &[u16]) -> bool {
        let Some(kit) = self.kit_for(role) else { return false };
        let place = Placement {
            at: self.frame.point(place.at),
            yaw: place.yaw + self.frame.facing as f32 * std::f32::consts::FRAC_PI_2,
            scale: place.scale,
        };
        let slots = slots.iter().map(|(s, m)| (Arc::from(*s), *m)).collect();
        let piece = self.global(piece);
        self.out.kits.push(KitUse { kit: Arc::from(kit), place, slots, piece, soft: false });
        self.cover(covers);
        true
    }

    /// Place the kit the town names for `role` ([`Dresser::kit_for`]) at `place` in the
    /// building's frame, part of no piece (drawn wherever the dressed thing stands: a field's
    /// crops), its material `slots` bound as [`Dresser::kit`]'s are. Not set dressing (that is
    /// [`crate::dressing`]'s alone): only the kit's soft parts are walked through. Places nothing
    /// and returns false when the town names no kit for the role.
    pub fn loose_kit(&mut self, role: &str, place: Placement, slots: &[(&str, u16)]) -> bool {
        let Some(kit) = self.kit_for(role) else { return false };
        let place = Placement {
            at: self.frame.point(place.at),
            yaw: place.yaw + self.frame.facing as f32 * std::f32::consts::FRAC_PI_2,
            scale: place.scale,
        };
        let slots = slots.iter().map(|(s, m)| (Arc::from(*s), *m)).collect();
        self.out.kits.push(KitUse { kit: Arc::from(kit), place, slots, piece: Decor::ALWAYS, soft: false });
        true
    }

    /// A one-off detail mesh in world coordinates, its near and mid levels drawn `until` those
    /// distances, part of `piece` (`u16::MAX`: of none); `soft` if it is walked through.
    pub fn detail(&mut self, lods: Arc<Lods>, until: [f32; 2], piece: u16, soft: bool) {
        let piece = self.global(piece);
        self.out.details.push(Detail { lods, until, piece, soft });
    }

    /// Draw `pieces` (of this building) by what this pass places instead of themselves.
    pub fn cover(&mut self, pieces: &[u16]) {
        for &p in pieces {
            let g = self.global(p);
            if let Err(at) = self.out.covered.binary_search(&g) {
                self.out.covered.insert(at, g);
            }
        }
    }
}

impl Settlement {
    /// Dress `buildings` (indices into the town's buildings) in `style` (the one it was planned
    /// in) on `land` (what it was planned on): their presentation, made with
    /// [`crate::Style::dress`] and then by the recipe's set dressing ([`crate::dressing`]; see
    /// [`crate::dress`]), then settled so nothing of it drawn z-fights
    /// ([`crate::draw::fights`]). Only a town that holds its hooks is dressed
    /// ([`Settlement::dressable`]): one handed over without them is a bug to dress.
    pub fn dress(&self, style: &dyn crate::Style, land: &Land, buildings: &[u32]) -> Dressed {
        assert!(self.dressable(), "a town handed over without its hooks cannot be dressed: dress one planned here");
        let mut out = Dressed::default();
        for &b in buildings {
            let start = out.decor.len() as u32;
            let (kits, details) = (out.kits.len() as u32, out.details.len() as u32);
            let mut d = Dresser::new(self, land, b, &mut out);
            style.dress(&mut d);
            crate::dressing::dress(&mut d);
            let end = out.decor.len() as u32;
            out.buildings.push((b, start..end));
            let parts = Parts { kits: kits..out.kits.len() as u32, details: details..out.details.len() as u32 };
            out.parts.push(parts);
        }
        crate::draw::settle(self, &mut out);
        out
    }

    /// The set dressing of `buildings` alone ([`crate::dressing`]): exactly what [`Self::dress`]
    /// places by the recipe's rules (each building's is its own, drawn by rule from its own
    /// seed), without the style's dressing or the settling only drawing needs. What a client
    /// wants of the whole town before it draws any of it (the solid kits light meets) costs
    /// this, not a dressing of every building.
    pub fn set_dressing(&self, land: &Land, buildings: &[u32]) -> Dressed {
        let mut out = Dressed::default();
        for &b in buildings {
            let mut d = Dresser::new(self, land, b, &mut out);
            crate::dressing::dress(&mut d);
        }
        out
    }
}
