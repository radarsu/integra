//! **Guides**: translucent, glowing shapes drawn into the scene to show what an action would do
//! before it is done: an aiming lane, the area an effect reaches, a placement footprint, a ring
//! round what would be hit. One look for all of them, so a player reads every one the same way.
//!
//! They are triangles the caller builds each frame ([`GuideMesh`] has the shapes), each vertex
//! naming its [`Look`] and where it lies in its shape, drawn after everything else in the scene
//! pass: depth-tested against the scene, never writing depth, laid over it as an emissive layer of
//! the opacity its pattern gives (so it reads in its own colour on bright sand and glows on dark
//! stone, without blowing either out). A guide whose [`Tint::through`] says so is drawn a second
//! time where it passes behind something, faint and hatched, so a lane behind a pillar still shows
//! where it goes; every other guide is simply hidden there, so what stands in front of a barrier,
//! a seal circle or a danger disc (a figure, a monster) is never hatched over. Shapes lying on the
//! ground are draped over it ([`GuideMesh::disc`], [`GuideMesh::track`]: the caller says how high the ground
//! is), lifted towards the camera a little in the vertex shader so they never fight it for depth,
//! and far enough to clear the ground cover standing on them (grass blades, low under the guide's
//! rim, would otherwise cut it into a flicker as they sway and as the guide moves through them).
//! Their patterns (flowing chevrons, rims, sweeps, scan lines) are drawn in the fragment shader,
//! anti-aliased from screen-space derivatives, and animated by [`Frame::time`](crate::Frame).
//!
//! Every tier draws them the same way (vertex and index buffers, one render-pass pipeline).

use bytemuck::{Pod, Zeroable};
use integra_math::vec::{add, cross, distance, dot, length, neg, normalize_or_zero, perpendicular, scale, sub};

use crate::uploads;

/// What a guide vertex draws (`GuideVertex::look`), and what its `coord` and `params` mean.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// A lane: `coord` = (metres along from its start, -1..1 across); `params` = (its length,
    /// how fast chevrons flow along it in m/s (0: none), metres between chevrons, metres it
    /// fades in over from the start).
    Lane = 1,
    /// A disc: `coord` = position relative to its centre in radii (-1..1); `params` = (rim width
    /// as a fraction of the radius, fill 0..1, how much of the rim is drawn 0..1 clockwise (a
    /// cooldown's progress), dashes round the rim (0: solid)).
    Disc = 2,
    /// A sphere's shell: `coord.x` = |cos| of the angle between its normal and the view; `params.x`
    /// = rim strength.
    Shell = 3,
    /// A face of a box: `coord` = 0..1 across the face; `params` = (the face's width and height
    /// in metres, edge width in metres, scan lines 0..1).
    Panel = 4,
    /// A glyph on a plane: `coord` = -1..1 across its square; `params.x` = which ([`Glyph`]).
    Glyph = 5,
    /// The cut a blade sweeps: `coord` = (how far across, 0 at the blade .. 1 at its reach, how
    /// old, 0 where the blade is now .. 1 where it was longest ago); `params` = (how bright its
    /// leading edge burns, how much of what it swept is filled in 0..1).
    Slash = 6,
    /// A sector lying on the ground (what a blow reaches): `coord` = (how far out, 0..1 of its
    /// radius, how far round, -1..1 of its half angle); `params` = (fill 0..1, rim width as a
    /// fraction of the radius).
    Sector = 7,
    /// A ward standing over the ground (a barrier): `coord` = (how far round, 0..1 from its first
    /// thread, how far up, 0 at its foot .. 1 at its crown); `params` = (|cos| of the angle between
    /// its normal and the view, threads round it, cells round it, cells up it).
    Ward = 8,
    /// A surge of light swirling inside a ball (a crystal's): marched through the ball along each
    /// ray from the eye, on the ball's near side only, its edge the ball's true silhouette (the
    /// mesh carrying it lies a little outside it). `coord` = (how fierce it is, 0 failing .. 1
    /// whole; how gathered it is, 0 .. 1 about to burst out); `params` = (the ball's middle, x, y,
    /// z; its radius).
    Orb = 9,
}

/// A [`Look::Glyph`]'s shape.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    /// An arrow pointing along the glyph's `forward`.
    Arrow = 0,
    /// A cross: "not here".
    Cross = 1,
    /// A dot with a ring: "here".
    Mark = 2,
    /// A blade's cut: a tapered crescent from the bottom left up to the top right (a strike).
    Blade = 3,
    /// Two chevrons stacked, pointing along `forward` (a launch, a rise).
    Rise = 4,
    /// A hook hanging from its eye, its point turned up at the left (what a wire catches on).
    Hook = 5,
}

/// One vertex of a guide.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct GuideVertex {
    pub position: [f32; 3],
    /// A [`Look`] as `f32`.
    pub look: f32,
    /// Where the vertex lies in its shape (see [`Look`]).
    pub coord: [f32; 2],
    /// The look's parameters (see [`Look`]).
    pub params: [f32; 4],
    /// Linear RGB light (above 1 blooms), and opacity (0..1) where the pattern is fully drawn.
    pub color: [f32; 4],
    /// 1 where it is drawn faint and hatched behind what hides it, else 0 ([`Tint::through`]).
    pub through: f32,
    /// 1 where it lies draped over the ground (a disc, a sector, a track), else 0: drawn over the
    /// ground cover standing on it (`guides.wgsl`'s `COVER`).
    pub draped: f32,
    /// How stark it is drawn, 0..1 ([`Tint::stark`]): its rim white-hot between dark edges, its
    /// inside held dark.
    pub stark: f32,
}

/// This frame's guides: triangles (three indices each) over `vertices`.
#[derive(Clone, Copy, Debug)]
pub struct Guides<'a> {
    pub vertices: &'a [GuideVertex],
    pub indices: &'a [u32],
}

impl Guides<'_> {
    /// No guides.
    pub const NONE: Guides<'static> = Guides { vertices: &[], indices: &[] };
}

/// How a guide glows: its colour (linear RGB, about 0..1), how bright (multiplies the colour;
/// above about 1 blooms), how opaque (0..1; see [`GuideVertex::color`]), and whether it shows,
/// faint and hatched, where the scene hides it (`through`: for what the player must follow past
/// an obstacle, an aiming lane; never for what stands in the world, which would hatch over
/// everything in front of it).
///
/// A **stark** tint ([`Tint::stark`]) is for what must be read at once on ground of any colour
/// and lightness (a warning of what is about to strike there): its rim (a disc's, a sector's, a
/// lane's edges) is drawn as a white-hot line between two dark edges, and its inside is held
/// darker, so the shape reads as light on dark wherever it lies, on pale sand as on dark moss,
/// with its hue in the glow round the line and in its fill. A stark rim is never drawn thinner
/// than a few pixels, and a thin one has no white core: its line stays in its hue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint {
    pub color: [f32; 3],
    pub glow: f32,
    pub opacity: f32,
    pub through: bool,
    /// How stark, 0..1 (see the type's docs; 0: as every other guide).
    pub starkness: f32,
}

impl Tint {
    /// Hidden wherever the scene hides it.
    pub fn new(color: [f32; 3], glow: f32, opacity: f32) -> Tint {
        Tint { color, glow, opacity, through: false, starkness: 0.0 }
    }

    /// The same tint, shown faint and hatched where the scene hides it.
    pub fn seen_through(self) -> Tint {
        Tint { through: true, ..self }
    }

    fn rgba(&self) -> [f32; 4] {
        let [r, g, b] = self.color;
        [r * self.glow, g * self.glow, b * self.glow, self.opacity.clamp(0.0, 1.0)]
    }

    /// [`GuideVertex::through`].
    fn through(&self) -> f32 {
        if self.through { 1.0 } else { 0.0 }
    }

    /// The same tint, drawn stark (see the type's docs).
    pub fn stark(self) -> Tint {
        Tint { starkness: 1.0, ..self }
    }

    /// The same tint, `factor` as opaque.
    pub fn faded(self, factor: f32) -> Tint {
        Tint { opacity: self.opacity * factor, ..self }
    }
}

/// Where the ground is: the height of the surface at `(x, z)` (none: nothing to lie on there).
pub type Ground<'a> = &'a dyn Fn(f32, f32) -> Option<f32>;

/// How a lane's chevrons move ([`Look::Lane`]): metres a second along it (0: still), metres
/// apart (0: none), and over how many metres from its start it fades in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flow {
    pub speed: f32,
    pub spacing: f32,
    pub fade_in: f32,
}

/// How a disc is drawn ([`Look::Disc`]): its rim's width as a fraction of the radius (no wider
/// than its mesh's [`GuideMesh::rims_at_most`]), its fill
/// (0..1), how much of the rim is drawn round clockwise (0..1: a cooldown's progress) and in how
/// many dashes (0: solid).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub rim: f32,
    pub fill: f32,
    pub progress: f32,
    pub dashes: f32,
}

impl Ring {
    /// A solid rim, `rim` of the radius wide, filled `fill`, drawn all round.
    pub fn new(rim: f32, fill: f32) -> Ring {
        Ring { rim, fill, progress: 1.0, dashes: 0.0 }
    }

    pub fn progress(self, progress: f32) -> Ring {
        Ring { progress, ..self }
    }

    pub fn dashed(self, dashes: f32) -> Ring {
        Ring { dashes, ..self }
    }

    fn params(&self) -> [f32; 4] {
        [self.rim, self.fill, self.progress, self.dashes]
    }

    /// The share of the radius round the centre that this ring leaves undrawn (0..1): none of a
    /// filled ring, all inside the rim of one without fill (`guides.wgsl`'s `disc` lights nothing
    /// else). What its [`Drape`] need not sample.
    pub fn hollow(&self) -> f32 {
        if self.fill > 0.0 { 0.0 } else { (1.0 - self.rim.max(RIM_LEAST)).max(0.0) }
    }
}

/// The narrowest a disc's rim is drawn, as a share of its radius (`guides.wgsl`'s `disc` holds
/// the same).
const RIM_LEAST: f32 = 0.005;

/// A draped vertex: its index and the ground's height there.
type Corner = Option<(u32, f32)>;

/// How far over the ground draped guides are built, metres (the vertex shader lifts them further,
/// towards the camera).
const DRAPE_LIFT: f32 = 0.02;
/// A draped cell whose corners differ in height by more than this spans a step (a platform's edge,
/// a wall's foot): it is left out rather than hung down the step like a curtain. A wider cell may
/// differ by as much as ground this steep rises across it ([`DRAPE_SLOPE`], [`stepped`]): a big
/// disc's cells are coarser, and at a fixed height a slope a small one lies on whole broke it into
/// pieces.
const DRAPE_STEP: f32 = 0.35;
/// The steepest ground a draped guide lies over unbroken, rise over run (about 50°: the land's
/// steepest slopes, with some to spare).
const DRAPE_SLOPE: f32 = 1.2;
/// How far inside a hollow disc's band ([`Ring::hollow`]) its drape still reaches, in cells: its
/// rim fades in over a pixel or so inside the band.
const HOLLOW_MARGIN: f32 = 1.0;

/// The finest a disc is draped at, metres between its grid's corners; bigger discs at this
/// doubled as often as keeps them within [`DRAPE_CELLS`] a side, smaller ones at it halved until
/// they have at least [`DRAPE_CELLS_LEAST`].
const DRAPE_CELL: f32 = 0.17;
const DRAPE_CELLS: f32 = 48.0;
const DRAPE_CELLS_LEAST: f32 = 8.0;

/// The size of the cells a disc of `radius` is draped on, metres: one of [`DRAPE_CELL`]'s powers
/// of two, so discs of nearly the same size share a grid.
fn drape_cell(radius: f32) -> f32 {
    let width = 2.0 * radius.max(0.01);
    let mut cell = DRAPE_CELL;
    while width / cell > DRAPE_CELLS {
        cell *= 2.0;
    }
    while width / cell < DRAPE_CELLS_LEAST {
        cell *= 0.5;
    }
    cell
}

/// A dome's columns round it, and rings up it, each one fewer than its points.
const DOME_SEGMENTS: usize = 72;
const DOME_RINGS: usize = 14;

/// The most a slash's blade turns between two edges drawn (radians, about 4.6°): edges further
/// apart are filled in along a curve through them ([`GuideMesh::slash`]).
const SLASH_TURN: f32 = 0.08;
/// The most pieces a slash fills in between two edges given.
const SLASH_SPLIT: usize = 12;

/// A shape over the ground, the ground under it sampled once and the shape built over it once:
/// what a guide that stays where it is can be drawn from frame after frame, only what changes from
/// frame to frame written anew, the ground asked again only when it may have changed. A disc lying
/// on the ground ([`Drape::disc`], drawn by [`GuideMesh::draped_disc`]: its look and tint written
/// anew), or a ward's dome standing on it ([`Drape::dome`], drawn by [`GuideMesh::ward`]: how each
/// point faces the eye, and how far its threads have turned); either draws nothing as the other.
///
/// **A disc's grid is the world's.** Its corners lie on multiples of its cell ([`drape_cell`]) in
/// world space, not round the disc's centre, so a disc that moves, grows or shrinks asks the
/// ground at the same points as it did the frame before, but for those it has just reached: a
/// [`Ground`] that remembers what it answered (the game's) answers those from memory.
#[derive(Clone, Debug, PartialEq)]
pub struct Drape(Draped);

#[derive(Clone, Debug, PartialEq)]
enum Draped {
    Disc {
        /// The disc's radius, metres.
        radius: f32,
        /// Each corner drawn: where it lies over the ground, and where in the disc (in radii from
        /// its centre).
        corners: Vec<([f32; 3], [f32; 2])>,
        /// The cells drawn: triangles over `corners`.
        indices: Vec<u32>,
    },
    Dome {
        radius: f32,
        height: f32,
        /// Every point, column by column from +z round towards +x, each from its foot to its
        /// crown: where it lies, its normal, and where it lies in the ward (how far round, how far
        /// up). They stand still as its threads turn (drawn turning round it), so the ground round
        /// its foot is asked once.
        points: Vec<([f32; 3], [f32; 3], [f32; 2])>,
    },
}

impl Drape {
    /// The ground under a disc of `radius` round `centre` (its `x` and `z`), where the disc is
    /// drawn: all of it, or only the band outside `hollow` of its radius ([`Ring::hollow`]: a
    /// ring without fill lights only its rim), so a thin ring asks the ground, and is built, along
    /// its rim alone.
    pub fn disc(centre: [f32; 3], radius: f32, hollow: f32, ground: Ground) -> Drape {
        if radius <= 0.0 {
            return Drape(Draped::Disc { radius, corners: Vec::new(), indices: Vec::new() });
        }
        let cell = drape_cell(radius);
        let first = |c: f32| ((c - radius) / cell).floor() as i32;
        let last = |c: f32| ((c + radius) / cell).ceil() as i32;
        let origin = [first(centre[0]), first(centre[2])];
        let cells = [
            (last(centre[0]) - origin[0]).max(1) as usize,
            (last(centre[2]) - origin[1]).max(1) as usize,
        ];
        let side = cells[0] + 1;
        // A corner's place relative to the centre.
        let at = |i: usize, j: usize| {
            ((origin[0] + i as i32) as f32 * cell - centre[0], (origin[1] + j as i32) as f32 * cell - centre[2])
        };
        // The cells reaching into the band, and every corner of theirs.
        let inner = hollow.clamp(0.0, 1.0) * radius - cell * HOLLOW_MARGIN;
        let mut wanted = vec![false; side * (cells[1] + 1)];
        for j in 0..cells[1] {
            for i in 0..cells[0] {
                let ((x0, z0), (x1, z1)) = (at(i, j), at(i + 1, j + 1));
                let near = (0.0f32.clamp(x0, x1)).hypot(0.0f32.clamp(z0, z1));
                let far = x0.abs().max(x1.abs()).hypot(z0.abs().max(z1.abs()));
                if near <= radius && far >= inner {
                    for (ci, cj) in [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)] {
                        wanted[cj * side + ci] = true;
                    }
                }
            }
        }
        let heights: Vec<Option<f32>> = (0..wanted.len())
            .map(|k| {
                // The corner's own place on the world's grid, so the same corner is the same point
                // whatever disc asks.
                let (i, j) = ((origin[0] + (k % side) as i32) as f32, (origin[1] + (k / side) as i32) as f32);
                if wanted[k] { ground(i * cell, j * cell) } else { None }
            })
            .collect();
        // The cells with ground under every corner and no step across them; each corner's vertex
        // made when the first cell drawn needs it.
        let mut corners = Vec::new();
        let mut indices = Vec::new();
        let mut made: Vec<Option<u32>> = vec![None; heights.len()];
        for j in 0..cells[1] {
            for i in 0..cells[0] {
                let around = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
                let [Some(a), Some(b), Some(c), Some(d)] = around.map(|(i, j)| heights[j * side + i]) else {
                    continue;
                };
                if stepped(&[a, b, c, d], cell * std::f32::consts::SQRT_2) {
                    continue;
                }
                let [a, b, c, d] = [(around[0], a), (around[1], b), (around[2], c), (around[3], d)].map(|((i, j), h)| {
                    *made[j * side + i].get_or_insert_with(|| {
                        let x = (origin[0] + i as i32) as f32 * cell;
                        let z = (origin[1] + j as i32) as f32 * cell;
                        let (dx, dz) = (x - centre[0], z - centre[2]);
                        corners.push(([x, h + DRAPE_LIFT, z], [dx / radius, dz / radius]));
                        (corners.len() - 1) as u32
                    })
                });
                indices.extend_from_slice(&[a, b, c, a, c, d]);
            }
        }
        Drape(Draped::Disc { radius, corners, indices })
    }

    /// A ward's dome `radius` round `centre` and `height` high over it: where `ground` round its
    /// foot lies lower than `centre`, its foot reaches down to it; where higher, the ground hides
    /// it.
    pub fn dome(centre: [f32; 3], radius: f32, height: f32, ground: Ground) -> Drape {
        if radius <= 0.0 || height <= 0.0 {
            return Drape(Draped::Dome { radius, height, points: Vec::new() });
        }
        let rings: Vec<(f32, f32, f32)> = (0..=DOME_RINGS)
            .map(|r| {
                let v = r as f32 / DOME_RINGS as f32;
                let (sin, cos) = (v * std::f32::consts::FRAC_PI_2).sin_cos();
                (v, sin, cos)
            })
            .collect();
        let mut points = Vec::with_capacity((DOME_SEGMENTS + 1) * (DOME_RINGS + 1));
        for s in 0..=DOME_SEGMENTS {
            let u = s as f32 / DOME_SEGMENTS as f32;
            let (sin, cos) = (u * std::f32::consts::TAU).sin_cos();
            let foot =
                (ground(centre[0] + radius * sin, centre[2] + radius * cos).unwrap_or(centre[1]) - centre[1]).min(0.0);
            for &(v, e_sin, e_cos) in &rings {
                let p = [
                    centre[0] + radius * e_cos * sin,
                    centre[1] + height * e_sin + foot * (1.0 - v).powi(6),
                    centre[2] + radius * e_cos * cos,
                ];
                let n = normalize_or_zero([e_cos * sin / radius, e_sin / height, e_cos * cos / radius]);
                points.push((p, n, [u, v]));
            }
        }
        Drape(Draped::Dome { radius, height, points })
    }
}

/// Guides being built for one frame, seen from `eye` (lanes face it, shells fade towards it).
#[derive(Clone, Debug, Default)]
pub struct GuideMesh {
    pub vertices: Vec<GuideVertex>,
    pub indices: Vec<u32>,
    eye: [f32; 3],
    /// The widest any disc's or sector's rim is drawn, metres ([`GuideMesh::rims_at_most`]).
    rim_most: f32,
}

impl GuideMesh {
    pub fn new(eye: [f32; 3]) -> GuideMesh {
        GuideMesh { vertices: Vec::new(), indices: Vec::new(), eye, rim_most: f32::INFINITY }
    }

    /// Every disc's and sector's rim drawn at most `metres` wide, whatever share of its radius it
    /// asks: one line weight for rings small and large, rather than a rim that fattens as its
    /// ring grows.
    pub fn rims_at_most(self, metres: f32) -> GuideMesh {
        GuideMesh { rim_most: metres, ..self }
    }

    /// `rim` (a share of `radius`), no wider than [`GuideMesh::rims_at_most`] allows.
    fn rim(&self, rim: f32, radius: f32) -> f32 {
        rim.min(self.rim_most / radius)
    }

    /// Where the guides are seen from.
    pub fn eye(&self) -> [f32; 3] {
        self.eye
    }

    /// What to hand the frame.
    pub fn guides(&self) -> Guides<'_> {
        Guides { vertices: &self.vertices, indices: &self.indices }
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    fn vertex(&mut self, position: [f32; 3], look: Look, coord: [f32; 2], params: [f32; 4], tint: &Tint) -> u32 {
        self.vertices.push(GuideVertex {
            position,
            look: look as u32 as f32,
            coord,
            params,
            color: tint.rgba(),
            through: tint.through(),
            draped: 0.0,
            stark: tint.starkness.clamp(0.0, 1.0),
        });
        (self.vertices.len() - 1) as u32
    }

    /// A vertex lying on the ground: [`GuideMesh::vertex`], drawn over the ground cover there.
    fn draped(&mut self, position: [f32; 3], look: Look, coord: [f32; 2], params: [f32; 4], tint: &Tint) -> u32 {
        let i = self.vertex(position, look, coord, params, tint);
        self.vertices[i as usize].draped = 1.0;
        i
    }

    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.indices.extend_from_slice(&[a, b, c, a, c, d]);
    }

    /// A lane through the air along `path` (at least two points), `width` metres wide, turned
    /// about its line to face the camera, its chevrons moving as `flow` says.
    pub fn lane(&mut self, path: &[[f32; 3]], width: f32, flow: Flow, tint: &Tint) {
        let path = dedup(path);
        if path.len() < 2 {
            return;
        }
        let length = path_length(&path);
        let mut along = 0.0;
        let mut previous: Option<(u32, u32)> = None;
        for i in 0..path.len() {
            if i > 0 {
                along += distance(path[i], path[i - 1]);
            }
            let tangent = normalize_or_zero(sub(path[(i + 1).min(path.len() - 1)], path[i.saturating_sub(1)]));
            let to_eye = normalize_or_zero(sub(self.eye, path[i]));
            let mut side = cross(tangent, to_eye);
            if dot(side, side) < 1e-8 {
                side = cross(tangent, [0.0, 1.0, 0.0]);
            }
            let side = scale(normalize_or_zero(side), width * 0.5);
            let params = [length, flow.speed, flow.spacing, flow.fade_in];
            let l = self.vertex(add(path[i], side), Look::Lane, [along, -1.0], params, tint);
            let r = self.vertex(sub(path[i], side), Look::Lane, [along, 1.0], params, tint);
            if let Some((pl, pr)) = previous {
                self.quad(pl, pr, r, l);
            }
            previous = Some((l, r));
        }
    }

    /// A lane lying on the ground under `path` (only `x` and `z` of each point count), `width`
    /// metres wide, draped over `ground`; like [`GuideMesh::lane`] otherwise. Where there is no
    /// ground, or a step, it breaks.
    pub fn track(&mut self, path: &[[f32; 3]], width: f32, ground: Ground, flow: Flow, tint: &Tint) {
        let path = dedup(path);
        if path.len() < 2 {
            return;
        }
        let length = path_length(&path);
        let mut along = 0.0;
        let mut previous: Option<(Corner, Corner)> = None;
        for i in 0..path.len() {
            if i > 0 {
                along += distance(path[i], path[i - 1]);
            }
            let tangent = sub(path[(i + 1).min(path.len() - 1)], path[i.saturating_sub(1)]);
            let flat = normalize_or_zero([tangent[0], 0.0, tangent[2]]);
            let side = [-flat[2] * width * 0.5, 0.0, flat[0] * width * 0.5];
            let params = [length, flow.speed, flow.spacing, flow.fade_in];
            let mut corner = |sign: f32| {
                let (x, z) = (path[i][0] + side[0] * sign, path[i][2] + side[2] * sign);
                ground(x, z).map(|h| (self.draped([x, h + DRAPE_LIFT, z], Look::Lane, [along, sign], params, tint), h))
            };
            let (l, r) = (corner(-1.0), corner(1.0));
            let span = if i > 0 { distance(path[i], path[i - 1]).hypot(width) } else { width };
            if let Some((Some(pl), Some(pr))) = previous
                && let (Some(cl), Some(cr)) = (l, r)
                && !stepped(&[pl.1, pr.1, cl.1, cr.1], span)
            {
                self.quad(pl.0, pr.0, cr.0, cl.0);
            }
            previous = Some((l, r));
        }
    }

    /// A disc of `radius` round `centre` (its `x` and `z`), draped over `ground`, drawn as `ring`
    /// says.
    pub fn disc(&mut self, centre: [f32; 3], radius: f32, ground: Ground, ring: Ring, tint: &Tint) {
        if radius <= 0.0 {
            return;
        }
        let ring = Ring { rim: self.rim(ring.rim, radius), ..ring };
        self.draped_disc(&Drape::disc(centre, radius, ring.hollow(), ground), ring, tint);
    }

    /// A disc over ground sampled before ([`Drape::disc`]): [`GuideMesh::disc`] without asking the
    /// ground again or building it again, for a disc that stays where it is from frame to frame.
    pub fn draped_disc(&mut self, drape: &Drape, ring: Ring, tint: &Tint) {
        let Drape(Draped::Disc { radius, corners, indices }) = drape else { return };
        let first = self.vertices.len() as u32;
        let ring = Ring { rim: self.rim(ring.rim, *radius), ..ring };
        let (params, color, through, stark) = (ring.params(), tint.rgba(), tint.through(), tint.starkness.clamp(0.0, 1.0));
        self.vertices.extend(corners.iter().map(|&(position, coord)| GuideVertex {
            position,
            look: Look::Disc as u32 as f32,
            coord,
            params,
            color,
            through,
            draped: 1.0,
            stark,
        }));
        self.indices.extend(indices.iter().map(|&i| first + i));
    }

    /// A flat disc on the plane through `centre` facing `normal` (an impact on a wall), lifted a
    /// little off it; otherwise as [`GuideMesh::disc`].
    pub fn disc_on(&mut self, centre: [f32; 3], normal: [f32; 3], radius: f32, ring: Ring, tint: &Tint) {
        let n = normalize_or_zero(normal);
        let (u, v) = basis(n);
        let c = add(centre, scale(n, DRAPE_LIFT));
        let params = Ring { rim: self.rim(ring.rim, radius), ..ring }.params();
        let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        let ids: Vec<u32> = corners
            .iter()
            .map(|&[a, b]| {
                let p = add(c, add(scale(u, a * radius), scale(v, b * radius)));
                self.vertex(p, Look::Disc, [a, b], params, tint)
            })
            .collect();
        self.quad(ids[0], ids[1], ids[2], ids[3]);
    }

    /// A sphere's shell of `radius` round `centre`: barely there face on, glowing at its rim.
    pub fn shell(&mut self, centre: [f32; 3], radius: f32, rim: f32, tint: &Tint) {
        if radius <= 0.0 {
            return;
        }
        let (rings, segments) = (14, 28);
        let around = turns(segments, |s| std::f32::consts::TAU * s as f32 / segments as f32);
        let first = self.vertices.len() as u32;
        for r in 0..=rings {
            let theta = std::f32::consts::PI * r as f32 / rings as f32;
            let (sin, cos) = (theta.sin(), theta.cos());
            for &(phi_sin, phi_cos) in &around {
                let n = [sin * phi_cos, cos, sin * phi_sin];
                let p = add(centre, scale(n, radius));
                let facing = dot(n, normalize_or_zero(sub(self.eye, p))).abs();
                self.vertex(p, Look::Shell, [facing, 0.0], [rim, 0.0, 0.0, 0.0], tint);
            }
        }
        let row = segments as u32 + 1;
        for r in 0..rings {
            for s in 0..segments as u32 {
                let a = first + r * row + s;
                self.quad(a, a + 1, a + row + 1, a + row);
            }
        }
    }

    /// A ward ([`Look::Ward`]) over its dome ([`Drape::dome`]): threads of light rising from
    /// `threads` points round its foot to its crown, the first `heading` radians round from +z
    /// towards +x, a lattice of cells between them; barely there face on, glowing where it turns
    /// away, its foot brightest.
    pub fn ward(&mut self, dome: &Drape, threads: u32, heading: f32, tint: &Tint) {
        let Drape(Draped::Dome { radius, height, points }) = dome else { return };
        if points.is_empty() {
            return;
        }
        // Cells about two metres round at the foot, and as many up it.
        let around =
            (std::f32::consts::TAU * radius / 2.0 / threads.max(1) as f32).round().max(1.0) * threads as f32;
        let up = (height * std::f32::consts::FRAC_PI_2 / 2.0).round().max(2.0);
        // Its pattern turned round it, its points where they stand.
        let turned = (heading / std::f32::consts::TAU).rem_euclid(1.0);
        let first = self.vertices.len() as u32;
        for &(p, n, [u, v]) in points {
            let facing = dot(n, normalize_or_zero(sub(self.eye, p))).abs();
            self.vertex(p, Look::Ward, [u - turned, v], [facing, threads as f32, around, up], tint);
        }
        let column = DOME_RINGS as u32 + 1;
        for s in 0..DOME_SEGMENTS as u32 {
            for r in 0..DOME_RINGS as u32 {
                let a = first + s * column + r;
                self.quad(a, a + column, a + column + 1, a + 1);
            }
        }
    }

    /// A globe ([`Look::Ward`] over a whole sphere): a ball of `radius` round `centre` drawn as a
    /// ward is (its foot the ball's lowest point, its crown the highest), threads of light rising
    /// from `threads` points round it, the first `heading` radians round from +z towards +x, a
    /// lattice of cells between them. Only the half of it facing the eye (`near`) or the half
    /// turned away (not `near`), so what is inside it (an [`GuideMesh::orb`]) can be drawn
    /// between them.
    pub fn globe(&mut self, centre: [f32; 3], radius: f32, threads: u32, heading: f32, near: bool, tint: &Tint) {
        if radius <= 0.0 {
            return;
        }
        let (rings, segments) = (28usize, 72usize);
        let around = (std::f32::consts::TAU * radius / 2.0 / threads.max(1) as f32).round().max(1.0) * threads as f32;
        let up = (radius * std::f32::consts::PI / 2.0).round().max(2.0);
        // Every half step round and up: the corners' and the cells' middles.
        let round = turns(2 * segments, |k| heading + k as f32 * 0.5 / segments as f32 * std::f32::consts::TAU);
        let rise = turns(2 * rings, |k| (k as f32 * 0.5 / rings as f32 - 0.5) * std::f32::consts::PI);
        // Where the point `s` half segments round and `r` half rings up lies, and its normal.
        let point = |s: usize, r: usize| {
            let ((sin, cos), (e_sin, e_cos)) = (round[s], rise[r]);
            let n = [e_cos * sin, e_sin, e_cos * cos];
            (add(centre, scale(n, radius)), n)
        };
        // Each corner's vertex, made when the first cell of this half drawn needs it (a corner is
        // the same point, normal and place whichever cell asks).
        let side = rings + 1;
        let mut made: Vec<Option<u32>> = vec![None; (segments + 1) * side];
        for s in 0..segments {
            for r in 0..rings {
                // Which half a cell is in, by its middle.
                let (mid, n) = point(2 * s + 1, 2 * r + 1);
                if (dot(n, sub(self.eye, mid)) > 0.0) != near {
                    continue;
                }
                let corners = [(s, r), (s + 1, r), (s + 1, r + 1), (s, r + 1)].map(|(a, b)| {
                    *made[a * side + b].get_or_insert_with(|| {
                        let (p, n) = point(2 * a, 2 * b);
                        let uv = [a as f32 / segments as f32, b as f32 / rings as f32];
                        let facing = dot(n, normalize_or_zero(sub(self.eye, p))).abs();
                        self.vertex(p, Look::Ward, uv, [facing, threads as f32, around, up], tint)
                    })
                });
                self.quad(corners[0], corners[1], corners[2], corners[3]);
            }
        }
    }

    /// A surge swirling inside a ball of `radius` round `centre` ([`Look::Orb`]): `fierce` how
    /// fierce it is (0 failing .. 1 whole), `gathered` how gathered (0 .. 1 about to burst out),
    /// in `tint`'s colour (its glow how bright, its opacity how dense). Drawn on the ball's near
    /// side only; draw a [`GuideMesh::globe`]'s far half before it and its near half after.
    pub fn orb(&mut self, centre: [f32; 3], radius: f32, fierce: f32, gathered: f32, tint: &Tint) {
        if radius <= 0.0 {
            return;
        }
        // A little outside the ball, so its polygons hold the whole of its silhouette.
        let (rings, segments, out) = (18usize, 36usize, radius * 1.05);
        let params = [centre[0], centre[1], centre[2], radius];
        let coord = [fierce.clamp(0.0, 1.0), gathered.clamp(0.0, 1.0)];
        let round = turns(segments, |s| s as f32 / segments as f32 * std::f32::consts::TAU);
        let first = self.vertices.len() as u32;
        for r in 0..=rings {
            let e = (r as f32 / rings as f32 - 0.5) * std::f32::consts::PI;
            let (e_sin, e_cos) = (e.sin(), e.cos());
            for &(sin, cos) in &round {
                let n = [e_cos * sin, e_sin, e_cos * cos];
                self.vertex(add(centre, scale(n, out)), Look::Orb, coord, params, tint);
            }
        }
        let row = segments as u32 + 1;
        for r in 0..rings as u32 {
            for s in 0..segments as u32 {
                let a = first + r * row + s;
                self.quad(a, a + 1, a + row + 1, a + row);
            }
        }
    }

    /// A ward standing as a wall ([`Look::Ward`]): along `path` (its foot, at least two points)
    /// and `height` metres up from each point, threads of light rising about every `spacing`
    /// metres along it and a lattice of cells between them, as [`GuideMesh::ward`]'s dome is
    /// drawn: barely there face on, glowing where it turns away, its foot brightest.
    pub fn curtain(&mut self, path: &[[f32; 3]], height: f32, spacing: f32, tint: &Tint) {
        let path = dedup(path);
        if path.len() < 2 || height <= 0.0 || spacing <= 0.0 {
            return;
        }
        let length = path_length(&path);
        let threads = (length / spacing).round().max(1.0);
        let around = threads * (spacing / 2.0).round().max(1.0);
        let up = (height / 2.0).round().max(2.0);
        let mut along = 0.0;
        let mut previous: Option<(u32, u32)> = None;
        for i in 0..path.len() {
            if i > 0 {
                along += distance(path[i], path[i - 1]);
            }
            let tangent = sub(path[(i + 1).min(path.len() - 1)], path[i.saturating_sub(1)]);
            let normal = normalize_or_zero([-tangent[2], 0.0, tangent[0]]);
            let top = add(path[i], [0.0, height, 0.0]);
            let u = along / length;
            let facing = |p: [f32; 3], eye: [f32; 3]| dot(normal, normalize_or_zero(sub(eye, p))).abs();
            let (fa, fb) = (facing(path[i], self.eye), facing(top, self.eye));
            let foot = self.vertex(path[i], Look::Ward, [u, 0.0], [fa, threads, around, up], tint);
            let crown = self.vertex(top, Look::Ward, [u, 1.0], [fb, threads, around, up], tint);
            if let Some((pf, pc)) = previous {
                self.quad(pf, foot, crown, pc);
            }
            previous = Some((foot, crown));
        }
    }

    /// A box from `min` to `max` as a hologram: faint faces, bright edges `edge` metres wide,
    /// scan lines rising over it (`scan`: 0..1).
    pub fn panel_box(&mut self, min: [f32; 3], max: [f32; 3], edge: f32, scan: f32, tint: &Tint) {
        let size = sub(max, min);
        // Each face: a corner, and the two edges from it (u, v).
        let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
            ([min[0], min[1], max[2]], [size[0], 0.0, 0.0], [0.0, size[1], 0.0]),
            ([max[0], min[1], min[2]], [-size[0], 0.0, 0.0], [0.0, size[1], 0.0]),
            ([min[0], min[1], min[2]], [0.0, 0.0, size[2]], [0.0, size[1], 0.0]),
            ([max[0], min[1], max[2]], [0.0, 0.0, -size[2]], [0.0, size[1], 0.0]),
            ([min[0], max[1], min[2]], [size[0], 0.0, 0.0], [0.0, 0.0, size[2]]),
            ([min[0], min[1], min[2]], [size[0], 0.0, 0.0], [0.0, 0.0, size[2]]),
        ];
        for (corner, u, v) in faces {
            let params = [length(u), length(v), edge, scan];
            let ids: Vec<u32> = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
                .iter()
                .map(|&[a, b]| {
                    self.vertex(add(corner, add(scale(u, a), scale(v, b))), Look::Panel, [a, b], params, tint)
                })
                .collect();
            self.quad(ids[0], ids[1], ids[2], ids[3]);
        }
    }

    /// The cut a blade sweeps ([`Look::Slash`]): `edges` from where the blade is now to where it
    /// was longest ago, each its inner end (at the blade), its outer end (as far as the blow
    /// reaches) and how old it is (0..1); `heat` how bright the leading edge burns, `fill` how much
    /// of what it swept is filled in (1: a sheet of light; 0: only its rim and its leading edge).
    ///
    /// The cut is drawn through the edges as a curve, not from one to the next in straight lines:
    /// between two edges the blade turned more than [`SLASH_TURN`] between, it is filled in along
    /// a centripetal Catmull-Rom spline through them and their neighbours (each end apart). Edges
    /// sampled once a frame (where a blade was drawn) are then drawn as the arc it swept at any
    /// frame rate, and edges already close together (a crescent's) are drawn as they are given.
    pub fn slash(&mut self, edges: &[([f32; 3], [f32; 3], f32)], heat: f32, fill: f32, tint: &Tint) {
        if edges.len() < 2 {
            return;
        }
        let params = [heat, fill.clamp(0.0, 1.0), 0.0, 0.0];
        let mut previous: Option<(u32, u32)> = None;
        let mut edge = |mesh: &mut GuideMesh, (inner, outer, age): ([f32; 3], [f32; 3], f32)| {
            let a = mesh.vertex(inner, Look::Slash, [0.0, age], params, tint);
            let b = mesh.vertex(outer, Look::Slash, [1.0, age], params, tint);
            if let Some((pa, pb)) = previous {
                mesh.quad(pa, pb, b, a);
            }
            previous = Some((a, b));
        };
        let last = edges.len() - 1;
        for i in 0..=last {
            if i > 0 {
                let (from, to) = (edges[i - 1], edges[i]);
                let turned = dot(normalize_or_zero(sub(from.1, from.0)), normalize_or_zero(sub(to.1, to.0)))
                    .clamp(-1.0, 1.0)
                    .acos();
                let steps = ((turned / SLASH_TURN).ceil() as usize).clamp(1, SLASH_SPLIT);
                if steps > 1 {
                    // The neighbours each side, or, at an end, where the edges would go on past it.
                    let before = if i >= 2 { edges[i - 2] } else { past(from, to, edges.get(i + 1)) };
                    let after =
                        if i < last { edges[i + 1] } else { past(to, from, i.checked_sub(2).map(|k| &edges[k])) };
                    for s in 1..steps {
                        let t = s as f32 / steps as f32;
                        let inner = catmull_rom([before.0, from.0, to.0, after.0], t);
                        let outer = catmull_rom([before.1, from.1, to.1, after.1], t);
                        edge(self, (inner, outer, from.2 + (to.2 - from.2) * t));
                    }
                }
            }
            edge(self, edges[i]);
        }
    }

    /// A sector of `radius` round `centre` (its `x` and `z`) facing `forward` (flat), `degrees`
    /// either side of it, draped over `ground` ([`Look::Sector`]): filled `fill` (0..1), its rim
    /// `rim` of the radius wide (no wider than [`GuideMesh::rims_at_most`]).
    #[allow(clippy::too_many_arguments)]
    pub fn sector(
        &mut self,
        centre: [f32; 3],
        forward: [f32; 3],
        radius: f32,
        degrees: f32,
        ground: Ground,
        fill: f32,
        rim: f32,
        tint: &Tint,
    ) {
        let f = normalize_or_zero([forward[0], 0.0, forward[2]]);
        if radius <= 0.0 || !f.iter().all(|v| v.is_finite()) {
            return;
        }
        let half = degrees.to_radians();
        // Rings about a sixth of a metre apart, spokes about as far apart at the rim.
        let rings = ((radius / 0.17).ceil() as usize).clamp(3, 16);
        let spokes = ((2.0 * half * radius / 0.17).ceil() as usize).clamp(4, 32);
        let params = [fill, self.rim(rim, radius), 0.0, 0.0];
        let yaw = f[0].atan2(f[2]);
        let mut grid: Vec<Corner> = Vec::with_capacity((rings + 1) * (spokes + 1));
        for j in 0..=rings {
            let r = radius * j as f32 / rings as f32;
            for i in 0..=spokes {
                let a = -1.0 + 2.0 * i as f32 / spokes as f32;
                let angle = yaw + a * half;
                let (x, z) = (centre[0] + r * angle.sin(), centre[2] + r * angle.cos());
                grid.push(
                    ground(x, z)
                        .map(|h| (self.draped([x, h + DRAPE_LIFT, z], Look::Sector, [r / radius, a], params, tint), h)),
                );
            }
        }
        // The widest cell's diagonal: the outermost ring's.
        let span = (radius / rings as f32).hypot(2.0 * half * radius / spokes as f32);
        for j in 0..rings {
            for i in 0..spokes {
                let at = |i: usize, j: usize| grid[j * (spokes + 1) + i];
                let (Some(a), Some(b), Some(c), Some(d)) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1))
                else {
                    continue;
                };
                if !stepped(&[a.1, b.1, c.1, d.1], span) {
                    self.quad(a.0, b.0, c.0, d.0);
                }
            }
        }
    }

    /// A glyph `size` metres across, centred on `centre`, lying on the plane facing `normal`, its
    /// top towards `forward` (an arrow points that way).
    pub fn glyph(
        &mut self,
        centre: [f32; 3],
        forward: [f32; 3],
        normal: [f32; 3],
        size: f32,
        glyph: Glyph,
        tint: &Tint,
    ) {
        let n = normalize_or_zero(normal);
        let mut f = sub(forward, scale(n, dot(forward, n)));
        if dot(f, f) < 1e-8 {
            f = basis(n).0;
        }
        let f = normalize_or_zero(f);
        let r = cross(f, n);
        let c = add(centre, scale(n, DRAPE_LIFT * 2.0));
        let half = size * 0.5;
        let params = [glyph as u32 as f32, 0.0, 0.0, 0.0];
        let ids: Vec<u32> = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
            .iter()
            .map(|&[a, b]| {
                let p = add(c, add(scale(r, a * half), scale(f, b * half)));
                self.vertex(p, Look::Glyph, [a, b], params, tint)
            })
            .collect();
        self.quad(ids[0], ids[1], ids[2], ids[3]);
    }
}

fn dedup(path: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let mut out: Vec<[f32; 3]> = Vec::with_capacity(path.len());
    for &p in path {
        if out.last().is_none_or(|&q| distance(p, q) > 1e-4) {
            out.push(p);
        }
    }
    out
}

/// `(sin, cos)` of `angle(k)` for every `k` in `0..=steps`.
fn turns(steps: usize, angle: impl Fn(usize) -> f32) -> Vec<(f32, f32)> {
    (0..=steps).map(|k| angle(k).sin_cos()).collect()
}

fn path_length(path: &[[f32; 3]]) -> f32 {
    path.windows(2).map(|w| distance(w[0], w[1])).sum()
}

/// Whether a draped cell whose corners lie at `heights`, `span` metres across at its widest, spans
/// a step: they differ by more than [`DRAPE_STEP`], and by more than ground [`DRAPE_SLOPE`] steep
/// rises across it.
fn stepped(heights: &[f32], span: f32) -> bool {
    spread(heights) > DRAPE_STEP.max(span * DRAPE_SLOPE)
}

fn spread(heights: &[f32]) -> f32 {
    let (lo, hi) = heights.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &h| (lo.min(h), hi.max(h)));
    hi - lo
}

/// Two unit vectors spanning the plane facing `n` (unit).
fn basis(n: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let u = neg(perpendicular(n));
    (u, cross(n, u))
}

/// Where a slash's edges would go on past its end `at`, `next` and `then` being the edges after it
/// inwards: one step on along the parabola through the three (along the line through two where
/// there are only two). The missing neighbour of an end, so the curve leaves it the way the edges
/// were turning, not along the chord to the next.
fn past(
    at: ([f32; 3], [f32; 3], f32),
    next: ([f32; 3], [f32; 3], f32),
    then: Option<&([f32; 3], [f32; 3], f32)>,
) -> ([f32; 3], [f32; 3], f32) {
    let on = |a: [f32; 3], b: [f32; 3], c: Option<[f32; 3]>| match c {
        Some(c) => add(sub(scale(a, 3.0), scale(b, 3.0)), c),
        None => sub(scale(a, 2.0), b),
    };
    (on(at.0, next.0, then.map(|t| t.0)), on(at.1, next.1, then.map(|t| t.1)), at.2)
}

/// The point `t` (0..1) of the way from `p[1]` to `p[2]` along the centripetal Catmull-Rom spline
/// through `p` (Barry and Goldman's pyramid, knots spaced by the square root of each chord: it
/// never loops or overshoots between unevenly spaced points).
fn catmull_rom(p: [[f32; 3]; 4], t: f32) -> [f32; 3] {
    let knot = |a: [f32; 3], b: [f32; 3]| distance(a, b).sqrt().max(1e-4);
    let t0 = 0.0;
    let t1 = t0 + knot(p[0], p[1]);
    let t2 = t1 + knot(p[1], p[2]);
    let t3 = t2 + knot(p[2], p[3]);
    let u = t1 + (t2 - t1) * t;
    let lerp = |a: [f32; 3], b: [f32; 3], ta: f32, tb: f32| add(scale(a, (tb - u) / (tb - ta)), scale(b, (u - ta) / (tb - ta)));
    let a1 = lerp(p[0], p[1], t0, t1);
    let a2 = lerp(p[1], p[2], t1, t2);
    let a3 = lerp(p[2], p[3], t2, t3);
    let b1 = lerp(a1, a2, t0, t2);
    let b2 = lerp(a2, a3, t1, t3);
    lerp(b1, b2, t1, t2)
}

/// The guides on the GPU: vertex and index buffers grown (to the next power of two) when a frame
/// needs more.
pub(crate) struct GuideBuffers {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    vertex_capacity: usize,
    index_capacity: usize,
    count: u32,
    /// Their tags, one per vertex, and how many it holds, while the tags pass is drawn and a
    /// frame has tagged one (`tags.rs`): none held otherwise.
    tags: Option<(wgpu::Buffer, usize)>,
    /// Whether this frame's guides have a tag but 0 (and `tags` holds them).
    tagged: bool,
}

impl GuideBuffers {
    pub(crate) fn new(device: &wgpu::Device) -> GuideBuffers {
        GuideBuffers {
            vertices: buffer(device, "guide vertices", 256 * size_of::<GuideVertex>(), wgpu::BufferUsages::VERTEX),
            indices: buffer(device, "guide indices", 1024 * 4, wgpu::BufferUsages::INDEX),
            vertex_capacity: 256,
            index_capacity: 1024,
            count: 0,
            tags: None,
            tagged: false,
        }
    }

    pub(crate) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, guides: &Guides) {
        let valid = guides.indices.iter().all(|&i| (i as usize) < guides.vertices.len());
        self.count = if valid { guides.indices.len() as u32 / 3 * 3 } else { 0 };
        if self.count == 0 {
            return;
        }
        if guides.vertices.len() > self.vertex_capacity {
            self.vertex_capacity = guides.vertices.len().next_power_of_two();
            self.vertices = buffer(
                device,
                "guide vertices",
                self.vertex_capacity * size_of::<GuideVertex>(),
                wgpu::BufferUsages::VERTEX,
            );
        }
        if guides.indices.len() > self.index_capacity {
            self.index_capacity = guides.indices.len().next_power_of_two();
            self.indices = buffer(device, "guide indices", self.index_capacity * 4, wgpu::BufferUsages::INDEX);
        }
        uploads::write_buffer(queue, &self.vertices, 0, bytemuck::cast_slice(guides.vertices));
        // Index writes must be a multiple of 4 bytes: u32s always are.
        uploads::write_buffer(queue, &self.indices, 0, bytemuck::cast_slice(&guides.indices[..self.count as usize]));
    }

    /// This frame's guides' tags ([`Tags::guides`](crate::Tags::guides): one per vertex, those
    /// missing 0), while the tags pass is drawn (`Some`); kept only while a frame tags one, and
    /// let go once the pass is not drawn.
    pub(crate) fn upload_tags(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        guides: &Guides,
        tags: Option<&[u32]>,
    ) {
        let Some(tags) = tags else {
            (self.tags, self.tagged) = (None, false);
            return;
        };
        let n = guides.vertices.len();
        let tags = &tags[..tags.len().min(n)];
        self.tagged = self.count > 0 && tags.iter().any(|&tag| tag != 0);
        if !self.tagged {
            return;
        }
        if self.tags.as_ref().is_none_or(|(_, capacity)| *capacity < n) {
            let capacity = n.next_power_of_two();
            self.tags = Some((buffer(device, "guide tags", capacity * size_of::<u32>(), wgpu::BufferUsages::VERTEX), capacity));
        }
        let Some((buffer, _)) = &self.tags else { return };
        uploads::write_buffer(queue, buffer, 0, bytemuck::cast_slice(tags));
        if tags.len() < n {
            let zeros = vec![0u32; n - tags.len()];
            uploads::write_buffer(queue, buffer, size_of_val(tags) as u64, bytemuck::cast_slice(&zeros));
        }
    }

    /// Draw the tagged guides into the tags image with `pipeline` (`tags.rs`), `view` and the
    /// scene's `depth` its groups 0 and 3: whether any was drawn.
    pub(crate) fn draw_tags(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        view: &wgpu::BindGroup,
        depth: &wgpu::BindGroup,
    ) -> bool {
        let (true, Some((tags, _))) = (self.tagged, &self.tags) else { return false };
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, view, &[0]);
        pass.set_bind_group(3, depth, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_vertex_buffer(1, tags.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.count, 0, 0..1);
        true
    }

    /// Indices drawn (each guide's triangles, drawn twice: hidden and in view).
    pub(crate) fn count(&self) -> u32 {
        self.count
    }

    /// Draw them: first what is hidden behind the scene (faint, hatched: only guides seen
    /// through), then what is in view.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        hidden: &wgpu::RenderPipeline,
        visible: &wgpu::RenderPipeline,
    ) {
        if self.count == 0 {
            return;
        }
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        for pipeline in [hidden, visible] {
            pass.set_pipeline(pipeline);
            pass.draw_indexed(0..self.count, 0, 0..1);
        }
    }
}

fn buffer(device: &wgpu::Device, label: &str, size: usize, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The vertex layout the guide pipelines read.
pub(crate) const ATTRIBUTES: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32, 2 => Float32x2, 3 => Float32x4, 4 => Float32x4, 5 => Float32, 6 => Float32,
    7 => Float32
];

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// A ring on flat ground round the origin: the vertices and indices its disc is built of, and
    /// how often the ground was asked.
    fn built(ring: Ring) -> (GuideMesh, usize) {
        let asked = Cell::new(0);
        let ground = |_: f32, _: f32| {
            asked.set(asked.get() + 1);
            Some(0.0)
        };
        let mut mesh = GuideMesh::new([0.0, 10.0, 10.0]);
        mesh.disc([0.0, 0.0, 0.0], 6.0, &ground, ring, &Tint::new([1.0; 3], 1.0, 1.0));
        (mesh, asked.get())
    }

    fn reach(v: &GuideVertex) -> f32 {
        v.coord[0].hypot(v.coord[1])
    }

    #[test]
    fn rims_are_no_wider_than_the_mesh_allows_whatever_the_size() {
        let ground = |_: f32, _: f32| Some(0.0);
        let tint = Tint::new([1.0; 3], 1.0, 1.0);
        // The rim (in metres) each disc, sector and draped disc is drawn with.
        let rims = |mesh: &GuideMesh| -> Vec<f32> {
            mesh.vertices
                .iter()
                .map(|v| if v.look == Look::Sector as u32 as f32 { v.params[1] } else { v.params[0] })
                .collect()
        };
        for radius in [0.5, 3.0, 12.0] {
            let mut mesh = GuideMesh::new([0.0, 10.0, 10.0]).rims_at_most(0.08);
            mesh.disc([0.0, 0.0, 0.0], radius, &ground, Ring::new(0.1, 0.2), &tint);
            mesh.disc_on([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], radius, Ring::new(0.1, 0.0), &tint);
            mesh.sector([0.0; 3], [0.0, 0.0, 1.0], radius, 60.0, &ground, 0.2, 0.1, &tint);
            let drape = Drape::disc([0.0; 3], radius, 0.0, &ground);
            mesh.draped_disc(&drape, Ring::new(0.1, 0.2), &tint);
            for rim in rims(&mesh) {
                assert!((rim * radius - (0.1 * radius).min(0.08)).abs() < 1e-5, "{radius} m: rim {rim}");
            }
        }
        // Unlimited, each is drawn as it asks.
        let mut mesh = GuideMesh::new([0.0, 10.0, 10.0]);
        mesh.disc([0.0; 3], 12.0, &ground, Ring::new(0.1, 0.2), &tint);
        assert!(rims(&mesh).iter().all(|&rim| rim == 0.1));
    }

    #[test]
    fn a_ring_without_fill_is_draped_along_its_rim_alone() {
        let (filled, filled_asked) = built(Ring::new(0.05, 0.2));
        let (hollow, hollow_asked) = built(Ring::new(0.05, 0.0));
        // The filled disc covers its middle; the hollow one only its rim and a margin inside it.
        assert!(filled.vertices.iter().any(|v| reach(v) < 0.1));
        let cell = drape_cell(6.0) / 6.0;
        assert!(hollow.vertices.iter().all(|v| reach(v) >= 0.95 - cell * (HOLLOW_MARGIN + 1.5)));
        // The band reaches the disc's edge.
        assert!(hollow.vertices.iter().any(|v| reach(v) >= 1.0));
        // Every corner of the rim's band is still there, so the rim is drawn whole.
        for k in 0..64 {
            let a = k as f32 / 64.0 * std::f32::consts::TAU;
            let at = [0.975 * a.cos(), 0.975 * a.sin()];
            let near = |v: &GuideVertex| (v.coord[0] - at[0]).hypot(v.coord[1] - at[1]) <= cell * 1.5;
            assert!(hollow.vertices.iter().any(near), "no vertex near the rim at {at:?}");
        }
        assert!(hollow_asked * 2 < filled_asked, "asked {hollow_asked} of {filled_asked}");
        assert!(hollow.indices.len() * 2 < filled.indices.len());
    }

    #[test]
    fn every_vertex_of_a_disc_belongs_to_a_cell_drawn() {
        for ring in [Ring::new(0.05, 0.2), Ring::new(0.05, 0.0)] {
            let (mesh, _) = built(ring);
            let mut used = vec![false; mesh.vertices.len()];
            for &i in &mesh.indices {
                used[i as usize] = true;
            }
            assert!(used.iter().all(|&u| u));
        }
    }

    #[test]
    fn a_big_disc_lies_whole_on_a_steep_slope_and_breaks_at_a_wall() {
        let tint = Tint::new([1.0; 3], 1.0, 1.0);
        // The cells a disc is drawn with, of all it would have on flat ground.
        let share = |radius: f32, ground: &dyn Fn(f32, f32) -> Option<f32>| {
            let flat = |_: f32, _: f32| Some(0.0);
            let count = |ground: Ground| {
                let mut mesh = GuideMesh::new([0.0, 10.0, 10.0]);
                mesh.disc([0.0; 3], radius, ground, Ring::new(0.05, 0.0), &tint);
                mesh.indices.len()
            };
            count(ground) as f32 / count(&flat) as f32
        };
        // A slope of 40° up the diagonal: a plunge's disc (its cells twice the finest) and a
        // bigger one lie on it whole, as a small one always did.
        let slope = |x: f32, z: f32| Some((x + z) * std::f32::consts::FRAC_1_SQRT_2 * 40f32.to_radians().tan());
        for radius in [1.0, 5.0, 9.0] {
            assert_eq!(share(radius, &slope), 1.0, "{radius} m on a 40° slope");
        }
        // A wall's foot a metre high across the middle still breaks it there, and only there.
        let wall = |x: f32, _: f32| Some(if x > 0.0 { 1.0 } else { 0.0 });
        for radius in [1.0, 5.0] {
            let drawn = share(radius, &wall);
            assert!((0.8..1.0).contains(&drawn), "{radius} m over a wall: {drawn}");
        }
    }

    #[test]
    fn discs_of_nearly_the_same_size_and_place_ask_the_ground_at_the_same_points() {
        let asked = |centre: [f32; 3], radius: f32| {
            let points = std::cell::RefCell::new(Vec::new());
            let ground = |x: f32, z: f32| {
                points.borrow_mut().push((x.to_bits(), z.to_bits()));
                Some(0.0)
            };
            Drape::disc(centre, radius, 0.0, &ground);
            points.into_inner()
        };
        let before = asked([3.31, 0.0, -7.06], 5.0);
        let after = asked([3.36, 0.0, -7.02], 4.97);
        let new = after.iter().filter(|p| !before.contains(p)).count();
        assert!(new * 10 < after.len(), "{new} of {} points are new", after.len());
    }

    /// What a battlefield's towers and crystals build of their guides in a frame, timed natively,
    /// part by part (the pieces `games/shinobi-society/web/src/pvp/towers.rs` and `crystals.rs`
    /// draw, over a made-up rolling ground), with a hash of the first frame built so a change meant
    /// to draw the same can be checked to: `cargo test -p integra-render --lib
    /// guides::tests::battlefield_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn battlefield_cost() {
        use std::hash::{Hash, Hasher};
        let ground = |x: f32, z: f32| Some(0.3 * (x * 0.7).sin() + 0.2 * (z * 0.5).cos());
        let eye = [-40.0, 14.0, 70.0];
        let towers: Vec<[f32; 3]> = [
            [-108.0, 27.0], [-57.0, 67.5], [-35.0, 66.0], [108.0, 27.0], [57.0, 67.5], [35.0, 66.0],
            [-108.0, -27.0], [-57.0, -67.5], [-35.0, -66.0], [108.0, -27.0], [57.0, -67.5], [35.0, -66.0],
        ]
        .iter()
        .map(|&[x, z]| [x, ground(x, z).unwrap(), z])
        .collect();
        let r = 1.6f32.hypot(1.6);
        let seals = [(1.45, Ring::new(0.04, 0.12)), (1.15, Ring::new(0.05, 0.0).dashed(18.0))];
        let tower_drapes: Vec<(Drape, Ring)> = towers
            .iter()
            .flat_map(|&c| seals.map(|(share, ring)| (Drape::disc(c, r * share, ring.hollow(), &ground), ring)))
            .collect();
        let threat_ring = Ring::new(0.22 / 27.0, 0.0).dashed(70.0);
        let threat = Drape::disc(towers[2], 27.0, threat_ring.hollow(), &ground);
        let crystals = [[0.0, 3.3, 86.0], [0.0, 3.3, -86.0]];
        let cr = 1.8;
        let rings = [(2.3, Ring::new(0.03, 0.1)), (1.95, Ring::new(0.05, 0.0).dashed(24.0)), (1.55, Ring::new(0.02, 0.0))];
        let crystal_drapes: Vec<(Drape, Ring)> = crystals
            .iter()
            .flat_map(|&c| rings.map(|(share, ring)| (Drape::disc([c[0], 0.0, c[2]], cr * share, ring.hollow(), &ground), ring)))
            .collect();
        let tint = Tint::new([0.3, 0.6, 1.0], 1.2, 0.7);
        let seals_frame = |mesh: &mut GuideMesh, _: f32| {
            for (drape, ring) in &tower_drapes {
                mesh.draped_disc(drape, *ring, &tint);
            }
        };
        let threat_frame = |mesh: &mut GuideMesh, _: f32| mesh.draped_disc(&threat, threat_ring, &tint);
        let domes: Vec<(usize, Drape)> = towers
            .iter()
            .enumerate()
            .filter(|(k, _)| k % 3 != 0)
            .map(|(k, &c)| (k, Drape::dome(c, r * 1.35, 10.0, &ground)))
            .collect();
        let wards_frame = |mesh: &mut GuideMesh, clock: f32| {
            for (k, dome) in &domes {
                let c = towers[*k];
                mesh.ward(dome, 6, clock * 0.1 + *k as f32, &tint);
                for (j, up) in [0.18f32, 0.5, 0.82].into_iter().enumerate() {
                    let centre = [c[0], c[1] + 9.0 * up, c[2]];
                    let ring = Ring::new(0.06, 0.0).dashed(9.0);
                    mesh.disc_on(centre, [0.0, 1.0, 0.0], r * (1.05 + 0.08 * j as f32), ring, &tint);
                }
            }
        };
        let towers_frame = |mesh: &mut GuideMesh, clock: f32| {
            seals_frame(mesh, clock);
            threat_frame(mesh, clock);
            wards_frame(mesh, clock);
        };
        let crystal_seals_frame = |mesh: &mut GuideMesh, _: f32| {
            for (drape, ring) in &crystal_drapes {
                mesh.draped_disc(drape, *ring, &tint);
            }
        };
        let balls_frame = |mesh: &mut GuideMesh, clock: f32| {
            for (k, &c) in crystals.iter().enumerate() {
                let heading = clock * 0.12 + k as f32;
                mesh.globe(c, cr, 8, heading, false, &tint);
                mesh.orb(c, cr * 0.985, 0.7, 0.0, &tint);
                mesh.globe(c, cr, 8, heading, true, &tint);
            }
        };
        let crystals_frame = |mesh: &mut GuideMesh, clock: f32| {
            crystal_seals_frame(mesh, clock);
            balls_frame(mesh, clock);
        };
        let runs = 300;
        type Frame<'a> = &'a dyn Fn(&mut GuideMesh, f32);
        let parts: [(&str, Frame); 7] = [
            ("towers", &towers_frame),
            ("  seal circles", &seals_frame),
            ("  threat", &threat_frame),
            ("  wards", &wards_frame),
            ("crystals", &crystals_frame),
            ("  seal circles", &crystal_seals_frame),
            ("  globes and orbs", &balls_frame),
        ];
        for (name, frame) in parts {
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            let mut sizes = (0, 0);
            let start = std::time::Instant::now();
            for i in 0..runs {
                let mut mesh = GuideMesh::new(eye);
                frame(&mut mesh, 1.0 + i as f32 * 0.016);
                if i == 0 {
                    bytemuck::cast_slice::<GuideVertex, u8>(&mesh.vertices).hash(&mut hash);
                    mesh.indices.hash(&mut hash);
                    sizes = (mesh.vertices.len(), mesh.indices.len());
                }
                std::hint::black_box(&mesh);
            }
            let ms = start.elapsed().as_secs_f64() * 1000.0 / runs as f64;
            println!("{name}: {ms:.3} ms a frame, {} vertices, {} indices, first frame {:016x}", sizes.0, sizes.1, hash.finish());
        }
    }

    /// A blade of reach 1 swept round the origin in the ground plane, an edge every `step`
    /// radians from where it is now (angle 0) back over `sweep`: as a smear samples it once a
    /// frame.
    fn swept(step: f32, sweep: f32) -> Vec<([f32; 3], [f32; 3], f32)> {
        let n = (sweep / step).round() as usize;
        (0..=n)
            .map(|k| {
                let a = -(k as f32) * step;
                let way = [a.cos(), 0.0, a.sin()];
                (scale(way, 0.4), way, k as f32 / n as f32)
            })
            .collect()
    }

    #[test]
    fn a_slash_sampled_sparsely_is_drawn_along_the_arc_it_swept() {
        // 30 frames a second of a blade turning 20 radians a second: 38° between samples.
        let edges = swept(0.66, 1.98);
        let mut mesh = GuideMesh::new([0.0, 5.0, 0.0]);
        mesh.slash(&edges, 1.0, 1.0, &Tint::new([1.0; 3], 1.0, 1.0));
        let outer: Vec<[f32; 3]> = mesh.vertices.iter().filter(|v| v.coord[0] == 1.0).map(|v| v.position).collect();
        assert!(outer.len() >= 3 * edges.len(), "filled in between the samples: {} edges drawn", outer.len());
        // Every edge drawn is on the blade's circle, to within 1.5% of its reach (a straight chord
        // 38° long sags 5.5% inside it).
        for p in &outer {
            assert!((length(*p) - 1.0).abs() < 0.015, "{p:?} off the arc by {}", length(*p) - 1.0);
        }
        // And each turns less than the most a slash turns between edges drawn.
        for pair in outer.windows(2) {
            assert!(dot(normalize_or_zero(pair[0]), normalize_or_zero(pair[1])).acos() <= SLASH_TURN + 1e-4);
        }
    }

    #[test]
    fn a_slash_sampled_finely_is_drawn_as_given() {
        let edges = swept(0.05, 1.5);
        let mut mesh = GuideMesh::new([0.0, 5.0, 0.0]);
        mesh.slash(&edges, 1.0, 1.0, &Tint::new([1.0; 3], 1.0, 1.0));
        assert_eq!(mesh.vertices.len(), 2 * edges.len());
    }

    #[test]
    fn hollow_follows_what_the_shader_lights() {
        assert_eq!(Ring::new(0.1, 0.3).hollow(), 0.0);
        assert!((Ring::new(0.1, 0.0).hollow() - 0.9).abs() < 1e-6);
        assert_eq!(Ring::new(1.5, 0.0).hollow(), 0.0);
        assert!((Ring::new(0.0, 0.0).hollow() - (1.0 - RIM_LEAST)).abs() < 1e-6);
    }
}

impl GuideBuffers {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        walk.buffer(crate::GpuUse::Frame, &self.vertices);
        walk.buffer(crate::GpuUse::Frame, &self.indices);
        if let Some((tags, _)) = &self.tags {
            walk.buffer(crate::GpuUse::Frame, tags);
        }
    }
}
