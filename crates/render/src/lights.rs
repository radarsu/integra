//! Local lights: the fires, lamps, lit windows, hearths and flashes that light what is round
//! them, and the lists the scene shaders read them from.
//!
//! A frame hands the renderer two kinds ([`Effects`](crate::Effects)): [`PointLight`]s, plain
//! and taken as they are (a spark, a flash of lightning) up to what the scene bears of them all
//! together ([`EffectLight`](crate::EffectLight)), and [`Lamp`]s, lights that stay where
//! they are (a paper lantern, a lit window, a brazier, a hearth seen through a door). A lamp has
//! a shape ([`LampShape`]: bare, or a paper lantern's soft cookie: dark under its base, bright
//! through its open top, faint bands of its ribs), may be a spot ([`Cone`]), flickers by its own
//! seed ([`Lamp::flicker`]) and may cast a hero shadow ([`Lamp::shadow`]). Every light, of both
//! kinds, fades out with its distance from the camera over the last part of
//! [`Settings::lamp_distance`](crate::Settings::lamp_distance), so a light leaving the reach dims
//! away rather than popping. Each light is then ranked by how much it matters to the camera
//! (its brightness over its distance, [`importance`]).
//!
//! - **`High`: clustered.** Up to [`MAX_CLUSTERED`] lights, the most important first, are binned
//!   on the CPU into a grid of clusters over the camera's view ([`CLUSTERS`]: tiles across the
//!   picture, slices exponential in depth out to the lamps' reach), each cluster listing the
//!   lights whose sphere reaches it (at most [`CLUSTER_LIGHTS`], the most important, and fewer
//!   beyond [`CROWD_DEPTH`]; at most [`CLUSTER_INDICES`] listings in all: past that, every
//!   cluster is held to the same cap, the largest that fits, so lamps filling the screen near the
//!   camera cannot leave the rest of the view unlit). Every lit surface (boxes, built meshes,
//!   kits, models, grass, smoke, the volumetric light's mist) reads only its own cluster's lights
//!   (lights_high.wgsl). Binning on the CPU is cheaper than a compute pass at a town's hundreds
//!   of lights, and the same everywhere: the budgets below are tests.
//! - **`Fallback`: the steady few.** The [`FALLBACK_LIGHTS`] most important, in the scene
//!   uniform ([`Steady`]): a light already shown keeps its place unless another outranks it by
//!   [`HOLD`], and a light coming or going fades in or out over [`FADE`] seconds instead of
//!   popping.
//! - **Hero shadows** (`High`, [`Settings::hero_shadows`](crate::Settings::hero_shadows)): the
//!   most important lamps that ask for a shadow, at most [`HERO_SHADOWS`] and none mattering
//!   less than [`HERO_SHARE`] of the most important, each a tile of a small depth atlas
//!   ([`HERO_TILE`] texels a side) seen from the lamp: along its cone, or for a lamp without one,
//!   downward over [`HERO_FOV`] (a hanging lantern's shadows fall below it). A lamp keeps its
//!   tile from frame to frame unless another outranks it by [`HOLD`]; a far lamp is drawn into
//!   only part of it ([`hero_scale`]). Boxes and meshes cast, those within the lamp's reach and
//!   not too small seen from it ([`HERO_LEAST`]: by their own size, without the sway margin), on
//!   the CPU and culled on the GPU alike; the ground and impostors do not. A point outside the
//!   tile's view is unshadowed.
//!
//! The list is public to other techniques ([`Renderer::local_lights`](crate::Renderer::local_lights)):
//! what a frame shaded with, in [`GpuLight`]'s layout, so a reflection or a water surface can
//! light itself from the same lamps (lights_high.wgsl's `lights` buffer, binding 20, holds the
//! same list on the GPU).

use bytemuck::{Pod, Zeroable};
use integra_math::vec::{cross, dot, normalize_or_zero};

use crate::frustum::Four;
use crate::math::{Mat4, Vec3};
use crate::uploads;

/// Lights the scene uniform holds at `Fallback` (and the most there are of them at once).
pub const FALLBACK_LIGHTS: usize = 8;
/// The most lights a frame's clusters list at `High` (the most important; the rest light
/// nothing).
pub const MAX_CLUSTERED: usize = 1024;
/// The cluster grid: tiles across the picture, tiles up it, slices in depth.
pub const CLUSTERS: [u32; 3] = [24, 14, 24];
/// The most lights one cluster lists (its most important).
pub const CLUSTER_LIGHTS: usize = 64;
/// The most lights a cluster lists beyond [`CROWD_DEPTH`]: far clusters are large and hold
/// many lamps, each of which lights little that is seen; their most important are kept.
pub const FAR_CLUSTER_LIGHTS: usize = 24;
/// Where clusters start listing at most [`FAR_CLUSTER_LIGHTS`], metres of view depth.
pub const CROWD_DEPTH: f32 = 40.0;
/// The most listings (a light in a cluster) all clusters hold together.
pub const CLUSTER_INDICES: usize = 65536;
/// The most lamps with a hero shadow at once.
pub const HERO_SHADOWS: usize = 4;
/// Texels per side of one hero shadow's tile (the atlas is two tiles a side).
pub const HERO_TILE: u32 = 1024;
/// The field of view of a hero shadow of a lamp without a cone, looking down, radians.
pub const HERO_FOV: f32 = 2.6;
/// The least a lamp's importance may be, as a share of the most important's that asks, to cast
/// a hero shadow: one that matters so much less lights too little for its shadow to be seen.
pub const HERO_SHARE: f32 = 0.05;
/// How near a lamp must be for its hero shadow's full tile, in its own reaches from the camera:
/// a tile's side is halved with each doubling of the distance past it, to [`HERO_COARSEST`].
pub const HERO_SHARP: f32 = 2.0;
/// The smallest share of its tile's side a hero shadow is drawn at.
pub const HERO_COARSEST: f32 = 0.25;
/// The least a caster may look across from its lamp to be drawn into a hero shadow: its radius
/// over its distance from the lamp, radians (a small fraction of a tile's texels; smaller ones
/// would darken next to nothing): by its own radius, without the sway margin its culling sphere
/// carries ([`crate::SWAY_MARGIN`]). The one caster test: the CPU's views
/// (`visibility::MeshView`) and cull.wgsl's `in_view` both make it, term for term.
pub const HERO_LEAST: f32 = 0.01;
/// How far one light must outrank another to take its place (a `Fallback` slot, a hero
/// shadow's tile), as a factor.
pub const HOLD: f32 = 1.5;
/// Seconds a `Fallback` light takes to fade in or out.
pub const FADE: f32 = 0.35;
/// Where the first depth slice ends, metres (nearer is all one slice).
const SLICE_NEAR: f32 = 1.0;
/// How far past the lamps' reach the slices go, metres (a light's own radius).
const SLICE_MARGIN: f32 = 16.0;
/// What a light at `Fallback` still matches itself by across frames: how far it may move,
/// metres.
const MATCH: f32 = 0.75;
/// Where the distance fade starts, as a share of the lamps' reach.
const FADE_FROM: f32 = 0.6;

/// A local light: a fire, a spark, a flash.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    pub position: [f32; 3],
    /// Where its light has faded to nothing, metres.
    pub radius: f32,
    /// Linear RGB.
    pub color: [f32; 3],
    /// Irradiance at 1 m, as a multiple of `color` (the sun is a few).
    pub intensity: f32,
}

/// A light that stays: a lantern, a lit window, a brazier, a hearth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    pub light: PointLight,
    /// A spot's cone (a window throwing its light out into the street); `None`: all round.
    pub cone: Option<Cone>,
    pub shape: LampShape,
    /// How much it flickers: 0 steady, 1 an open fire.
    pub flicker: f32,
    /// Its own flicker's seed: two lamps never flicker alike.
    pub seed: u32,
    /// It casts a hero shadow when it is among the most important that ask
    /// ([`Settings::hero_shadows`](crate::Settings::hero_shadows)).
    pub shadow: bool,
}

impl Lamp {
    /// A bare light of `light`, all round, steady, no shadow.
    pub fn bare(light: PointLight) -> Lamp {
        Lamp { light, cone: None, shape: LampShape::Bare, flicker: 0.0, seed: 0, shadow: false }
    }
}

/// A spot's cone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cone {
    /// Where it shines (unit).
    pub direction: [f32; 3],
    /// Half-angles, radians: full inside `inner`, nothing outside `outer`.
    pub inner: f32,
    pub outer: f32,
}

/// What a lamp's light passes through on its way out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LampShape {
    /// Nothing: as bright every way.
    Bare,
    /// A hanging paper lantern: its base darkens what is right under it, its open top lights
    /// what is above it brightly, its ribs band the light faintly.
    Paper,
}

/// A light as the shaders read it (lights.wgsl `LocalLight`): 64 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GpuLight {
    /// xyz: position; w: radius, metres.
    pub position: [f32; 4],
    /// rgb: colour × intensity (irradiance at 1 m); w: its shape (0 bare, 1 paper).
    pub color: [f32; 4],
    /// xyz: a spot's direction; w: the cosine of its outer half-angle (-2: no cone).
    pub axis: [f32; 4],
    /// x: 1 / (cos inner − cos outer); y: its hero shadow's tile (-1: none); z: 1 for an effect's
    /// light, held back by what the scene already holds (balance.rs `EffectLight`), 0 for a lamp;
    /// w: unused.
    pub extra: [f32; 4],
}

/// How much a light of `brightness` (colour × intensity, its strongest channel) and `radius`
/// matters seen from `d2` square metres away.
pub fn importance(brightness: f32, radius: f32, d2: f32) -> f32 {
    brightness * (radius * radius) / (d2 + radius * radius)
}

/// A lamp's flicker at `time` seconds: a factor about 1 (at most `flicker` × a fifth either
/// way), from its seed, as a flame behind paper wavers ([`waver`]).
pub fn flicker(flicker: f32, seed: u32, time: f32) -> f32 {
    if flicker <= 0.0 {
        return 1.0;
    }
    1.0 + flicker.min(1.0) * 0.2 * waver(seed, time)
}

/// How a flame of seed `seed` wavers at `time` seconds: an irregular wave in -1..1 (three sines
/// of incommensurate rates, phased by the seed), the same for the same seed and time. What a
/// lamp's light flickers by ([`flicker`]); a caller drawing a flame's own glow (a lantern's
/// paper, a carving's ink) with the same seed and time wavers in step with its light, and one
/// wanting it faster or slower scales the time it asks at.
pub fn waver(seed: u32, time: f32) -> f32 {
    let p = (seed.wrapping_mul(0x9e37_79b9) >> 8) as f32 / (1u32 << 24) as f32 * std::f32::consts::TAU;
    let t = time % 3600.0;
    0.5 * (t * 7.3 + p).sin() + 0.3 * (t * 13.1 + p * 2.7).sin() + 0.2 * (t * 23.7 + p * 4.1).sin()
}

/// The share of a light's own light left at `d` metres from the camera when lights reach
/// `reach` metres: 1, fading to nothing over the last part.
pub fn distance_fade(d: f32, reach: f32) -> f32 {
    let from = reach * FADE_FROM;
    if d <= from {
        return 1.0;
    }
    let t = ((d - from) / (reach - from).max(1e-3)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// One frame's lights, gathered: each as the shaders read it, with its importance, and whether
/// it asks for a hero shadow. Most important first.
#[derive(Default)]
pub(crate) struct Gathered {
    pub(crate) lights: Vec<GpuLight>,
    pub(crate) importance: Vec<f32>,
    pub(crate) shadow: Vec<bool>,
    /// Each light's importance and where it came (the plain lights, then the lamps), ranked; and
    /// the ranking's scratch.
    ranks: Vec<(f32, u32)>,
    scratch: Vec<(f32, u32)>,
    /// How strong each that is ranked shines this frame, by where it came.
    strengths: Vec<f32>,
}

/// Every light of a frame flickered and faded as the camera at `eye` sees it at `time`, those
/// that still light anything and reach into `visible` (a sphere test), most important first.
pub(crate) fn gather(
    points: &[PointLight],
    lamps: &[Lamp],
    eye: [f32; 3],
    time: f32,
    reach: f32,
    visible: impl Fn([f32; 3], f32) -> bool,
    out: &mut Gathered,
) {
    out.ranks.clear();
    out.strengths.resize(points.len() + lamps.len(), 0.0);
    // The light that came `at` its place: a plain one, or a lamp's.
    let mut rank = |at: usize, light: &PointLight, lamp: Option<&Lamp>| {
        if !(light.radius > 0.0 && light.intensity > 0.0 && light.position.iter().all(|v| v.is_finite())) {
            return;
        }
        let d2: f32 = (0..3).map(|i| (light.position[i] - eye[i]).powi(2)).sum();
        // Out of reach (faded to nothing) before anything is worked out for it.
        if d2 >= reach * reach {
            return;
        }
        let fade = distance_fade(d2.sqrt(), reach);
        let scale = lamp.map_or(1.0, |lamp| flicker(lamp.flicker, lamp.seed, time));
        let strength = light.intensity * scale * fade;
        if strength <= 0.0 || !visible(light.position, light.radius) {
            return;
        }
        let brightness = shone(light, strength).into_iter().fold(0.0, f32::max);
        if brightness > 0.0 {
            out.ranks.push((importance(brightness, light.radius, d2), at as u32));
            out.strengths[at] = strength;
        }
    };
    for (at, light) in points.iter().enumerate() {
        rank(at, light, None);
    }
    for (at, lamp) in lamps.iter().enumerate() {
        rank(points.len() + at, &lamp.light, Some(lamp));
    }
    // Most important first; equal ones keep the order they came in.
    crate::sort::stable_descending(&mut out.ranks, &mut out.scratch);
    out.lights.clear();
    out.importance.clear();
    out.shadow.clear();
    let (ranks, strengths) = (&out.ranks, &out.strengths);
    out.lights.extend(ranks.iter().map(|&(_, at)| {
        let at = at as usize;
        match at.checked_sub(points.len()) {
            None => GpuLight::of(&points[at], strengths[at], None),
            Some(lamp) => GpuLight::of(&lamps[lamp].light, strengths[at], Some(&lamps[lamp])),
        }
    }));
    out.importance.extend(ranks.iter().map(|&(importance, _)| importance));
    let casts = |at: usize| at >= points.len() && lamps[at - points.len()].shadow;
    out.shadow.extend(ranks.iter().map(|&(_, at)| casts(at as usize)));
}

/// What `light` gives off `strength` strong: its colour, none of it under nothing.
fn shone(light: &PointLight, strength: f32) -> [f32; 3] {
    light.color.map(|c| c.max(0.0) * strength)
}

impl GpuLight {
    /// `light`, `strength` strong: a plain one, or `lamp`'s, with its cone and shape.
    fn of(light: &PointLight, strength: f32, lamp: Option<&Lamp>) -> GpuLight {
        let (axis, extra) = match lamp.and_then(|lamp| lamp.cone.as_ref()) {
            Some(cone) => {
                let d = normalize_or_zero(cone.direction);
                let (inner, outer) = (cone.inner.min(cone.outer).cos(), cone.outer.cos());
                ([d[0], d[1], d[2], outer], [1.0 / (inner - outer).max(1e-3), -1.0, f32::from(lamp.is_none()), 0.0])
            }
            None => ([0.0, -1.0, 0.0, -2.0], [0.0, -1.0, f32::from(lamp.is_none()), 0.0]),
        };
        let shape = match lamp.map_or(LampShape::Bare, |lamp| lamp.shape) {
            LampShape::Bare => 0.0,
            LampShape::Paper => 1.0,
        };
        let ([x, y, z], [r, g, b]) = (light.position, shone(light, strength));
        GpuLight { position: [x, y, z, light.radius], color: [r, g, b, shape], axis, extra }
    }
}

/// The camera the clusters are laid over.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ClusterCamera {
    pub(crate) eye: Vec3,
    pub(crate) right: Vec3,
    pub(crate) up: Vec3,
    pub(crate) forward: Vec3,
    pub(crate) tan_half_fov: f32,
    pub(crate) aspect: f32,
    /// Where the last slice ends, metres.
    pub(crate) far: f32,
}

impl ClusterCamera {
    /// The clusters over `camera` seen at `aspect`, for lamps reaching `reach` metres
    /// ([`Settings::lamp_distance`](crate::Settings::lamp_distance)).
    pub(crate) fn new(camera: &crate::Camera, aspect: f32, reach: f32) -> ClusterCamera {
        let crate::CameraAxes { forward, right, up } = camera.axes();
        ClusterCamera {
            eye: camera.eye,
            right,
            up,
            forward,
            tan_half_fov: (camera.fov_y * 0.5).tan(),
            aspect,
            far: cluster_far(reach, camera.far),
        }
    }

    /// Its depth slices, worked out once for a binning.
    fn slices(&self) -> Slices {
        let mut starts = [f32::INFINITY; CLUSTERS[2] as usize + 1];
        for (k, start) in starts.iter_mut().enumerate().take(CLUSTERS[2] as usize) {
            *start = if k == 0 {
                0.0
            } else {
                SLICE_NEAR * (self.far / SLICE_NEAR).powf((k - 1) as f32 / (CLUSTERS[2] - 1) as f32)
            };
        }
        Slices(starts)
    }

    /// The uniform's `depth`: x: SLICE_NEAR; y: (slices − 1) / ln(far / SLICE_NEAR); zw: unused.
    fn depth(&self) -> [f32; 4] {
        [SLICE_NEAR, (CLUSTERS[2] - 1) as f32 / (self.far / SLICE_NEAR).ln(), 0.0, 0.0]
    }
}

/// A camera's depth slices: the view depth each starts at, and after the last, where it ends (it
/// reaches on without end): slice `s` spans `0[s]..0[s + 1]`.
struct Slices([f32; CLUSTERS[2] as usize + 1]);

impl Slices {
    /// The slice of view depth `z`, all of them asked at once: less than the logarithm it takes to
    /// work it out.
    fn slice(&self, z: f32) -> usize {
        self.0[1..].iter().map(|&start| u32::from(start < z)).sum::<u32>() as usize
    }
}

/// What binning a frame's lights did, for the stats and the budgets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClusterStats {
    /// Lights listed (at most [`MAX_CLUSTERED`]).
    pub lights: u32,
    /// Listings: a light in a cluster (at most [`CLUSTER_INDICES`]).
    pub listings: u32,
    /// The most lights one cluster lists (at most [`CLUSTER_LIGHTS`]).
    pub most: u32,
    /// Listings left out: a full cluster, or all of them full.
    pub dropped: u32,
    /// Clusters a light's bounds were tested against: the binning's work.
    pub visits: u32,
}

/// The clusters' lists, as binding 21 holds them: one word per cluster (its first listing's
/// index into this same array, shifted up 8 bits, and how many it lists), then the listings
/// (light indices).
pub(crate) struct Binned {
    pub(crate) words: Vec<u32>,
    /// Each light's clusters, slice by slice, light by light in the order they came.
    reaches: Vec<Reach>,
    /// Per slice, the reaches' corners: +1 where a rectangle starts, −1 past where it ends, in
    /// each direction (a row and a column wider than the grid).
    edges: Vec<i32>,
    counts: Vec<u32>,
    /// Per cluster, where its next listing goes while the listings are written.
    cursor: Vec<u32>,
    pub(crate) stats: ClusterStats,
}

/// The clusters one light reaches in one slice: a rectangle of them.
#[derive(Clone, Copy)]
struct Reach {
    /// The light's index (one of at most [`MAX_CLUSTERED`]).
    light: u16,
    slice: u8,
    /// Its first cluster's column and row (the leftmost, the lowest).
    x: u8,
    y: u8,
    /// Clusters across, rows up.
    width: u8,
    rows: u8,
}

const _: () = assert!(MAX_CLUSTERED <= 1 << 16 && CLUSTERS[0] < 256 && CLUSTERS[1] < 256 && CLUSTERS[2] <= 32);

/// The largest cap every cluster can be held to with all of them within `budget` listings
/// together, and how many listings that leaves over (each of as many clusters above the cap may
/// keep one more).
fn fill_cap(counts: &[u32], budget: usize) -> (u32, usize) {
    let most = counts.iter().copied().max().unwrap_or(0) as usize;
    // How many clusters list more than k, for each k: what raising the cap past k costs.
    let mut above = vec![0usize; most + 1];
    for &count in counts {
        above[count as usize] += 1;
    }
    for k in (0..most).rev() {
        above[k] += above[k + 1];
    }
    let (mut cap, mut used) = (0usize, 0usize);
    while cap < most && used + above[cap + 1] <= budget {
        cap += 1;
        used += above[cap];
    }
    let extra = if cap < most { budget - used } else { 0 };
    (cap as u32, extra)
}

/// Clusters in the grid.
pub const CLUSTER_COUNT: usize = (CLUSTERS[0] * CLUSTERS[1] * CLUSTERS[2]) as usize;

impl Binned {
    pub(crate) fn new() -> Binned {
        Binned {
            words: Vec::new(),
            reaches: Vec::new(),
            edges: Vec::new(),
            counts: vec![0; CLUSTER_COUNT],
            cursor: Vec::new(),
            stats: ClusterStats::default(),
        }
    }

    /// Bin `lights` (most important first) into the clusters over `camera`: first which
    /// clusters each light reaches and how many reach each cluster, then each cluster's room
    /// (its cap, the budget), then the listings, each cluster's in the order the lights came.
    pub(crate) fn bin(&mut self, lights: &[GpuLight], camera: &ClusterCamera) {
        let lights = &lights[..lights.len().min(MAX_CLUSTERED)];
        let [tx, ty, _] = CLUSTERS;
        let slices = camera.slices();
        let starts = &slices.0;
        self.reaches.clear();
        // Of a light's four edges on the picture: which way each lies from its middle (left, right,
        // down, up), what the picture's own are a metre away, and the tiles between those.
        let ways = [-1.0, 1.0, -1.0, 1.0];
        let (wide, tall) = (camera.tan_half_fov * camera.aspect, camera.tan_half_fov);
        let (extents, tiles) = (Four::of([wide, wide, tall, tall]), [tx, tx, ty, ty].map(|n| n as f32));
        let last = Four::of(tiles.map(|n| n - 1.0));
        let (ways, tiles) = (Four::of(ways), Four::of(tiles));
        for (i, light) in lights.iter().enumerate() {
            let p = [light.position[0], light.position[1], light.position[2]];
            let r = light.position[3];
            let rel = [p[0] - camera.eye[0], p[1] - camera.eye[1], p[2] - camera.eye[2]];
            let (cx, cy, cz) = (dot(rel, camera.right), dot(rel, camera.up), dot(rel, camera.forward));
            if cz + r <= 0.0 {
                continue;
            }
            let (z0, z1) = ((cz - r).max(0.0), cz + r);
            let middle = Four::of([cx, cx, cy, cy]);
            for (s, slab) in starts.windows(2).enumerate().skip(slices.slice(z0)) {
                if slab[0] >= z1 {
                    break;
                }
                let (za, zb) = (slab[0].max(z0).max(0.05), slab[1].min(z1).max(0.05));
                // The sphere's widest cross-section within the slab, as seen at its depths.
                let near = if cz >= za && cz <= zb { 0.0 } else { (za - cz).abs().min((zb - cz).abs()) };
                let w = (r * r - near * near).max(0.0).sqrt();
                // Each edge is seen farthest out where it is nearest, if it is on its own side of the
                // middle, and else where it is farthest.
                let edges = middle.plus(ways.times(Four::splat(w)));
                let depths =
                    Four::splat(0.0).at_most(edges).choose(Four::of([zb, za, zb, za]), Four::of([za, zb, za, zb]));
                let seen = edges.over(depths).over(extents);
                if seen.times(ways).under(Four::splat(-1.0)).bits() != 0 {
                    continue;
                }
                // Off the picture's edge is its first or last tile.
                let at = seen.plus(Four::splat(1.0)).times(Four::splat(0.5)).times(tiles);
                let [ax, bx, ay, by] = at.most(Four::splat(0.0)).least(last).lanes().map(|tile| tile as u8);
                self.reaches.push(Reach {
                    light: i as u16,
                    slice: s as u8,
                    x: ax,
                    y: ay,
                    width: bx - ax + 1,
                    rows: by - ay + 1,
                });
            }
        }
        // How many lights reach each cluster: each rectangle's corners marked, then summed up
        // and across each slice.
        let (ex, ey) = (tx as usize + 1, ty as usize + 1);
        self.edges.clear();
        self.edges.resize(ex * ey * CLUSTERS[2] as usize, 0);
        let mut visits = 0;
        for reach in &self.reaches {
            let (w, h) = (reach.width as usize, reach.rows as usize);
            visits += w * h;
            let at = (reach.slice as usize * ey + reach.y as usize) * ex + reach.x as usize;
            self.edges[at] += 1;
            self.edges[at + w] -= 1;
            self.edges[at + h * ex] -= 1;
            self.edges[at + h * ex + w] += 1;
        }
        // Each cluster lists at most its cap, its most important; where its listings go; and which
        // slices have a cluster that more reach than that, a bit each.
        let mut full = 0u32;
        let mut at = CLUSTER_COUNT as u32;
        self.cursor.resize(CLUSTER_COUNT, 0);
        let (per_slice, row) = ((tx * ty) as usize, tx as usize);
        let by_slice = self.counts.chunks_exact_mut(per_slice).zip(self.cursor.chunks_exact_mut(per_slice));
        let by_slice = by_slice.zip(self.edges.chunks_exact(ex * ey)).zip(starts).enumerate();
        for (slice, (((counts, cursors), edges), &start)) in by_slice {
            let cap = if start >= CROWD_DEPTH { FAR_CLUSTER_LIGHTS } else { CLUSTER_LIGHTS } as u32;
            let mut over = false;
            let mut columns = [0i32; CLUSTERS[0] as usize];
            let rows = counts.chunks_exact_mut(row).zip(cursors.chunks_exact_mut(row)).zip(edges.chunks_exact(ex));
            for ((counts, cursors), edges) in rows {
                let mut across = 0;
                for (((count, cursor), edge), column) in counts.iter_mut().zip(cursors).zip(edges).zip(&mut columns) {
                    across += edge;
                    *column += across;
                    let reaching = *column as u32;
                    over |= reaching > cap;
                    *count = reaching.min(cap);
                    *cursor = at;
                    at += *count;
                }
            }
            full |= u32::from(over) << slice;
        }
        // Over the budget, every cluster is held to the same cap, the largest that fits
        // (water-filling), so a few lamps filling the screen cannot take every listing and leave
        // the rest of the view unlit; the nearest clusters take what the cap leaves over.
        if at as usize - CLUSTER_COUNT > CLUSTER_INDICES {
            full = u32::MAX;
            let (cap, extra) = fill_cap(&self.counts, CLUSTER_INDICES);
            let mut extra = extra;
            at = CLUSTER_COUNT as u32;
            for (count, cursor) in self.counts.iter_mut().zip(&mut self.cursor) {
                let allowed = if *count > cap && extra > 0 {
                    extra -= 1;
                    cap + 1
                } else {
                    cap
                };
                *count = (*count).min(allowed);
                *cursor = at;
                at += *count;
            }
        }
        let listings = at as usize - CLUSTER_COUNT;
        // Every listing's slot is written below: only slots past the last frame's are cleared.
        self.words.resize(CLUSTER_COUNT + listings, 0);
        for ((word, &count), &cursor) in self.words.iter_mut().zip(&self.counts).zip(&self.cursor) {
            *word = cursor << 8 | count;
        }
        // The listings, light by light: each cluster's in the order the lights came (most
        // important first, so a full cluster keeps its most important).
        for reach in &self.reaches {
            let width = reach.width as usize;
            let first = ((reach.slice as u32 * ty + reach.y as u32) * tx + reach.x as u32) as usize;
            for row in 0..reach.rows as usize {
                let at = first + row * tx as usize;
                let cursors = &mut self.cursor[at..at + width];
                if full >> reach.slice & 1 != 0 {
                    for (cluster, cursor) in (at..).zip(cursors) {
                        let word = self.words[cluster];
                        if *cursor < (word >> 8) + (word & 0xff) {
                            self.words[*cursor as usize] = reach.light as u32;
                            *cursor += 1;
                        }
                    }
                } else {
                    for cursor in cursors {
                        self.words[*cursor as usize] = reach.light as u32;
                        *cursor += 1;
                    }
                }
            }
        }
        self.stats = ClusterStats {
            lights: lights.len() as u32,
            listings: listings as u32,
            most: self.counts.iter().copied().max().unwrap_or(0),
            dropped: (visits - listings) as u32,
            visits: visits as u32,
        };
    }
}

/// The cluster grid's uniform (lights_high.wgsl `ClusterGrid`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct GridUniform {
    /// xyz: clusters along x, y and depth; w: lights listed.
    size: [f32; 4],
    /// x: where the first slice ends; y: slices per ln(depth / x) (see [`ClusterCamera::depth`]).
    depth: [f32; 4],
    /// Each hero shadow's view-projection, its tile in the atlas.
    hero: [[[f32; 4]; 4]; HERO_SHADOWS],
    /// x: hero shadows drawn; y: 1 / atlas size, texels; zw: unused.
    hero_info: [f32; 4],
    /// Per hero shadow, the share of its tile's side it is drawn at ([`hero_scale`]).
    hero_scale: [f32; 4],
}

/// A hero shadow chosen for a frame: which gathered light, and its view.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hero {
    /// The light's position (what it is known by from frame to frame).
    pub(crate) at: [f32; 3],
    /// How far its light reaches, metres.
    pub(crate) reach: f32,
    /// The share of its tile's side it is drawn at ([`hero_scale`]).
    pub(crate) scale: f32,
    pub(crate) view_proj: Mat4,
}

impl Hero {
    /// Its frustum's planes.
    pub(crate) fn planes(&self) -> [[f32; 4]; 6] {
        crate::frustum_planes(&self.view_proj.0)
    }
}

/// The view a hero shadow of `light` is drawn from.
fn hero_view(light: &GpuLight) -> Mat4 {
    let p = [light.position[0], light.position[1], light.position[2]];
    let r = light.position[3];
    let (dir, fov) = if light.axis[3] > -1.5 {
        (
            normalize_or_zero([light.axis[0], light.axis[1], light.axis[2]]),
            (2.0 * light.axis[3].clamp(-1.0, 1.0).acos()).min(HERO_FOV),
        )
    } else {
        ([0.0, -1.0, 0.0], HERO_FOV)
    };
    let reference = if dir[1].abs() > 0.99 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
    let side = normalize_or_zero(cross(dir, reference));
    let up = cross(side, dir);
    let target = [p[0] + dir[0], p[1] + dir[1], p[2] + dir[2]];
    shadow_perspective(fov.max(0.2), 0.05, r.max(0.2)).mul(&Mat4::look_at(p, target, up))
}

/// A square perspective projection in a shadow map's depth convention (the standard one: `near`
/// at 0, `far` at 1, as every shadow caster's pipeline draws), field of view `fov` radians.
fn shadow_perspective(fov: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fov * 0.5).tan();
    let range = 1.0 / (near - far);
    Mat4([[f, 0.0, 0.0, 0.0], [0.0, f, 0.0, 0.0], [0.0, 0.0, far * range, -1.0], [0.0, 0.0, near * far * range, 0.0]])
}

/// The share of its tile's side the hero shadow of a light reaching `reach` metres is drawn at,
/// `distance` metres from the camera: whole while it is near ([`HERO_SHARP`]), halved with each
/// doubling of the distance past that, never below [`HERO_COARSEST`]. Its shadow covers less of
/// the picture the farther it is, so fewer texels hold as much of it as the picture shows.
pub(crate) fn hero_scale(reach: f32, distance: f32) -> f32 {
    let mut scale = 1.0;
    let mut near = HERO_SHARP * reach;
    while distance > near && scale > HERO_COARSEST {
        scale *= 0.5;
        near *= 2.0;
    }
    scale
}

/// Choose which lights cast hero shadows this frame, seen from `eye`: the most important of those
/// that ask, at most `count`, none mattering less than [`HERO_SHARE`] of the most important, a
/// light that had a tile keeping it unless outranked by [`HOLD`]. Marks each chosen light's tile
/// in `gathered`.
pub(crate) fn choose_heroes(gathered: &mut Gathered, held: &[Hero], count: usize, eye: [f32; 3]) -> Vec<Hero> {
    let count = count.min(HERO_SHADOWS);
    if count == 0 {
        return Vec::new();
    }
    let same = |a: [f32; 3], b: [f32; 4]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>() < MATCH * MATCH;
    // Indices rise in list order, so the stable sort breaks ties by index.
    let mut ranked: Vec<(f32, u32)> = (0..gathered.lights.len())
        .filter(|&i| gathered.shadow[i])
        .map(|i| {
            let kept = held.iter().any(|h| same(h.at, gathered.lights[i].position));
            (gathered.importance[i] * if kept { HOLD } else { 1.0 }, i as u32)
        })
        .collect();
    crate::sort::stable_descending(&mut ranked, &mut Vec::new());
    let least = ranked.first().map_or(0.0, |r| r.0 * HERO_SHARE);
    ranked
        .into_iter()
        .take(count)
        .take_while(|r| r.0 >= least)
        .enumerate()
        .map(|(tile, (_, i))| {
            let light = &mut gathered.lights[i as usize];
            light.extra[1] = tile as f32;
            let at = [light.position[0], light.position[1], light.position[2]];
            let distance = (0..3).map(|k| (at[k] - eye[k]).powi(2)).sum::<f32>().sqrt();
            Hero { at, reach: light.position[3], scale: hero_scale(light.position[3], distance), view_proj: hero_view(light) }
        })
        .collect()
}

/// The cluster grid's uniform for `camera`, `listed` lights and `heroes`.
pub(crate) fn grid_uniform(camera: &ClusterCamera, listed: usize, heroes: &[Hero], atlas: u32) -> GridUniform {
    let mut u = GridUniform::zeroed();
    u.size = [CLUSTERS[0] as f32, CLUSTERS[1] as f32, CLUSTERS[2] as f32, listed as f32];
    u.depth = camera.depth();
    for (i, hero) in heroes.iter().enumerate() {
        u.hero[i] = hero.view_proj.0;
    }
    u.hero_info = [heroes.len() as f32, 1.0 / atlas.max(1) as f32, 0.0, 0.0];
    for (i, hero) in heroes.iter().enumerate() {
        u.hero_scale[i] = hero.scale;
    }
    u
}

/// Where the clusters' lights end at most: the lamps' reach, and a light's radius beyond it.
pub(crate) fn cluster_far(reach: f32, camera_far: f32) -> f32 {
    (reach + SLICE_MARGIN).min(camera_far).max(SLICE_NEAR * 4.0)
}

/// Bytes the light list takes on the GPU at `High`: the lights, the grid's words and listings,
/// and its uniform (not the hero atlas).
pub const fn list_bytes() -> usize {
    MAX_CLUSTERED * size_of::<GpuLight>() + (CLUSTER_COUNT + CLUSTER_INDICES) * 4 + size_of::<GridUniform>()
}

/// The lights of a `Fallback` frame: the steady few (see the module documentation).
#[derive(Default)]
pub(crate) struct Steady {
    held: Vec<Held>,
    last: Option<f32>,
}

#[derive(Clone, Copy)]
struct Held {
    light: GpuLight,
    weight: f32,
    wanted: bool,
}

impl Steady {
    /// This frame's lights from `gathered`, at `time`: `still` (a still picture) settles every
    /// fade at once.
    pub(crate) fn pick(&mut self, gathered: &Gathered, time: f32, still: bool, most: usize) -> Vec<GpuLight> {
        let dt = match self.last {
            Some(last) if !still => (time - last).clamp(0.0, 0.25),
            _ => f32::INFINITY,
        };
        self.last = Some(time);
        let same = |a: &GpuLight, b: &GpuLight| {
            (0..3).map(|k| (a.position[k] - b.position[k]).powi(2)).sum::<f32>() < MATCH * MATCH
        };
        // Each held light finds itself among this frame's (the nearest that matches).
        let mut taken = vec![false; gathered.lights.len()];
        let mut found: Vec<Option<usize>> = Vec::with_capacity(self.held.len());
        for h in &self.held {
            let at = (0..gathered.lights.len()).find(|&i| !taken[i] && same(&h.light, &gathered.lights[i]));
            if let Some(i) = at {
                taken[i] = true;
            }
            found.push(at);
        }
        // Who should be shown: the most important, those held counting `HOLD` times more.
        // Indices rise in list order, so the stable sort breaks ties by index.
        let mut ranked: Vec<(f32, u32)> = (0..gathered.lights.len())
            .map(|i| (gathered.importance[i] * if taken[i] { HOLD } else { 1.0 }, i as u32))
            .collect();
        crate::sort::stable_descending(&mut ranked, &mut Vec::new());
        let wanted: Vec<usize> = ranked.iter().take(FALLBACK_LIGHTS.min(most)).map(|&(_, i)| i as usize).collect();
        for (h, at) in self.held.iter_mut().zip(&found) {
            match at {
                Some(i) => {
                    h.light = gathered.lights[*i];
                    h.wanted = wanted.contains(i);
                }
                None => h.wanted = false,
            }
        }
        for &i in &wanted {
            if !taken[i] && self.held.len() < FALLBACK_LIGHTS {
                self.held.push(Held { light: gathered.lights[i], weight: 0.0, wanted: true });
            }
        }
        let step = if dt.is_finite() { dt / FADE } else { 1.0 };
        for h in &mut self.held {
            h.weight = if h.wanted { (h.weight + step).min(1.0) } else { (h.weight - step).max(0.0) };
        }
        self.held.retain(|h| h.wanted || h.weight > 0.0);
        self.held
            .iter()
            .map(|h| {
                let mut light = h.light;
                let w = h.weight * h.weight * (3.0 - 2.0 * h.weight);
                light.color = [light.color[0] * w, light.color[1] * w, light.color[2] * w, light.color[3]];
                light.extra[1] = -1.0;
                light
            })
            .collect()
    }
}

/// The lights' storage, the grid's and its uniform, and the hero shadows' atlas, at `High`.
pub(crate) struct Gpu {
    pub(crate) uniform: wgpu::Buffer,
    pub(crate) lights: wgpu::Buffer,
    pub(crate) words: wgpu::Buffer,
    pub(crate) atlas: wgpu::Texture,
    pub(crate) atlas_view: wgpu::TextureView,
    /// Texels per side of the atlas (1: no hero shadows).
    pub(crate) atlas_size: u32,
}

fn hero_atlas(device: &wgpu::Device, heroes: bool) -> (wgpu::Texture, wgpu::TextureView, u32) {
    let size = if heroes { HERO_TILE * 2 } else { 1 };
    let atlas = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hero shadows"),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = atlas.create_view(&wgpu::TextureViewDescriptor::default());
    (atlas, view, size)
}

impl Gpu {
    /// The atlas made anew: full size when there are hero shadows, a stand-in texel when not
    /// (the bind groups that read it are made again after).
    pub(crate) fn set_heroes(&mut self, device: &wgpu::Device, heroes: bool) {
        (self.atlas, self.atlas_view, self.atlas_size) = hero_atlas(device, heroes);
    }

    pub(crate) fn new(device: &wgpu::Device, heroes: bool) -> Gpu {
        let buffer = |label, size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let (atlas, atlas_view, atlas_size) = hero_atlas(device, heroes);
        Gpu {
            uniform: buffer("light grid", size_of::<GridUniform>(), wgpu::BufferUsages::UNIFORM),
            lights: buffer("lights", MAX_CLUSTERED * size_of::<GpuLight>(), wgpu::BufferUsages::STORAGE),
            words: buffer("light clusters", (CLUSTER_COUNT + CLUSTER_INDICES) * 4, wgpu::BufferUsages::STORAGE),
            atlas,
            atlas_view,
            atlas_size,
        }
    }

    /// Its bindings in the view-and-lighting group (and the volumetric light's).
    pub(crate) fn entries(&self) -> [wgpu::BindGroupEntry<'_>; 4] {
        [
            wgpu::BindGroupEntry { binding: 19, resource: self.uniform.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 20, resource: self.lights.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 21, resource: self.words.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 22, resource: wgpu::BindingResource::TextureView(&self.atlas_view) },
        ]
    }
}

/// A frame's local lights, kept from frame to frame: what lights the frame (see the module
/// documentation), on the GPU at `High`.
pub(crate) struct Local {
    pub(crate) gpu: Option<Gpu>,
    gathered: Gathered,
    binned: Binned,
    steady: Steady,
    /// This frame's hero shadows.
    pub(crate) heroes: Vec<Hero>,
    /// What the frame shades with.
    pub(crate) shaded: Vec<GpuLight>,
    /// The light the frame's scene lays on open ground (irradiance: balance.rs).
    pub(crate) held: f32,
    pub(crate) stats: ClusterStats,
    /// With no local lights the shader skips cluster reads. Only signal the transition.
    empty: bool,
}

/// What a frame's lights are decided from.
pub(crate) struct LightFrame<'a> {
    pub(crate) points: &'a [PointLight],
    pub(crate) lamps: &'a [Lamp],
    pub(crate) camera: ClusterCamera,
    pub(crate) time: f32,
    /// A still picture: `Fallback`'s fades settle at once.
    pub(crate) still: bool,
    /// [`Settings::lamp_distance`](crate::Settings::lamp_distance).
    pub(crate) reach: f32,
    /// Hero shadows asked for.
    pub(crate) heroes: usize,
    /// The most lights shaded ([`Settings::lights`](crate::Settings::lights)).
    pub(crate) most: usize,
}

impl Local {
    /// The local lights at `high` or not, with the hero shadows' atlas if `heroes` (a renderer
    /// made with hero shadows on has it from the start).
    pub(crate) fn new(device: &wgpu::Device, high: bool, heroes: bool) -> Local {
        Local {
            gpu: high.then(|| Gpu::new(device, heroes)),
            gathered: Gathered::default(),
            binned: Binned::new(),
            steady: Steady::default(),
            heroes: Vec::new(),
            shaded: Vec::new(),
            held: 0.0,
            stats: ClusterStats::default(),
            empty: true,
        }
    }

    /// Decide this frame's lights, those reaching into `visible`: at `High` written to the GPU,
    /// at `Fallback` into `points` (returning how many).
    pub(crate) fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        frame: &LightFrame<'_>,
        visible: impl Fn([f32; 3], f32) -> bool,
        points: &mut [GpuLight; FALLBACK_LIGHTS],
    ) -> usize {
        let camera = &frame.camera;
        gather(frame.points, frame.lamps, camera.eye, frame.time, frame.reach, visible, &mut self.gathered);
        let Some(gpu) = &self.gpu else {
            self.heroes.clear();
            self.shaded = self.steady.pick(&self.gathered, frame.time, frame.still, frame.most);
            for (slot, light) in points.iter_mut().zip(&self.shaded) {
                *slot = *light;
            }
            self.stats = ClusterStats { lights: self.shaded.len() as u32, ..ClusterStats::default() };
            return self.shaded.len();
        };
        let heroes = if gpu.atlas_size > 1 { frame.heroes } else { 0 };
        self.heroes = choose_heroes(&mut self.gathered, &self.heroes, heroes, camera.eye);
        let listed = self.gathered.lights.len().min(MAX_CLUSTERED).min(frame.most);
        if listed == 0 && self.heroes.is_empty() {
            self.stats = ClusterStats::default();
            self.shaded.clear();
            if !self.empty {
                let grid = grid_uniform(camera, 0, &self.heroes, gpu.atlas_size);
                uploads::write_buffer(queue, &gpu.uniform, 0, bytemuck::bytes_of(&grid));
                self.empty = true;
            }
            return 0;
        }
        self.empty = false;
        self.binned.bin(&self.gathered.lights[..listed], camera);
        self.stats = self.binned.stats;
        self.shaded.clear();
        self.shaded.extend_from_slice(&self.gathered.lights[..listed]);
        if listed > 0 {
            uploads::write_buffer(queue, &gpu.lights, 0, bytemuck::cast_slice(&self.shaded));
        }
        uploads::write_buffer(queue, &gpu.words, 0, bytemuck::cast_slice(&self.binned.words));
        let grid = grid_uniform(camera, listed, &self.heroes, gpu.atlas_size);
        uploads::write_buffer(queue, &gpu.uniform, 0, bytemuck::bytes_of(&grid));
        0
    }
}

/// A frame's local lights assigned to the clusters over a camera as the renderer assigns them at
/// `High` (gathered against the camera's frustum, ranked, binned), without the uploads. For tools
/// and the performance guards (`bench/`): what clustered lighting costs a frame on the CPU.
pub struct LightGrid {
    camera: ClusterCamera,
    frustum: crate::Frustum,
    reach: f32,
    gathered: Gathered,
    binned: Binned,
}

impl LightGrid {
    /// The clusters over `camera` seen at `aspect`, for lamps reaching `reach` metres
    /// ([`Settings::lamp_distance`](crate::Settings::lamp_distance)), as a frame builds them.
    pub fn new(camera: &crate::Camera, aspect: f32, reach: f32) -> LightGrid {
        let up = camera.axes().up;
        let view = Mat4::look_at(camera.eye, camera.target, up);
        let projection = Mat4::perspective(camera.fov_y, aspect, camera.near, camera.far);
        LightGrid {
            camera: ClusterCamera::new(camera, aspect, reach),
            frustum: crate::Frustum::new(crate::frustum_planes(&projection.mul(&view).0)),
            reach,
            gathered: Gathered::default(),
            binned: Binned::new(),
        }
    }

    /// Assign a frame's lights at `time`: those that light anything and reach into the view,
    /// most important first, binned into the clusters. Returns how many reach into the view.
    pub fn assign(&mut self, points: &[PointLight], lamps: &[Lamp], time: f32) -> usize {
        let frustum = &self.frustum;
        let visible = |c: [f32; 3], r: f32| frustum.intersects_sphere(c, r);
        gather(points, lamps, self.camera.eye, time, self.reach, visible, &mut self.gathered);
        self.binned.bin(&self.gathered.lights, &self.camera);
        self.gathered.lights.len()
    }

    /// Where the clusters' last slice ends, metres of view depth (nearer than the camera's far
    /// plane: the lamps' reach and a light's radius beyond it).
    pub fn far(&self) -> f32 {
        self.camera.far
    }

    /// The last assignment's lights, as the shaders read them, most important first: a frame
    /// that shades at most `n` ([`Settings::lights`](crate::Settings::lights)) shades the first
    /// `n` of them.
    pub fn lights(&self) -> &[GpuLight] {
        &self.gathered.lights
    }

    /// What the last assignment's binning did.
    pub fn stats(&self) -> ClusterStats {
        self.binned.stats
    }
}

/// The view-and-lighting group's entries for the light list, at `High` (lights_high.wgsl), seen
/// by `visibility`.
pub(crate) fn layout_entries(visibility: wgpu::ShaderStages) -> [wgpu::BindGroupLayoutEntry; 4] {
    let buffer = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    [
        buffer(19, wgpu::BufferBindingType::Uniform),
        buffer(20, wgpu::BufferBindingType::Storage { read_only: true }),
        buffer(21, wgpu::BufferBindingType::Storage { read_only: true }),
        wgpu::BindGroupLayoutEntry {
            binding: 22,
            visibility,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> ClusterCamera {
        ClusterCamera {
            eye: [0.0, 2.0, 0.0],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            forward: [0.0, 0.0, -1.0],
            tan_half_fov: (55f32.to_radians() * 0.5).tan(),
            aspect: 16.0 / 9.0,
            far: cluster_far(120.0, 400.0),
        }
    }

    fn light(p: [f32; 3], r: f32) -> GpuLight {
        GpuLight {
            position: [p[0], p[1], p[2], r],
            color: [1.0, 0.7, 0.4, 1.0],
            axis: [0.0, -1.0, 0.0, -2.0],
            extra: [0.0, -1.0, 0.0, 0.0],
        }
    }

    /// A town at dusk, lit end to end ahead of the camera: a lamp, a window or a doorway every
    /// few metres over a couple of hundred metres square.
    fn town(n: usize) -> Vec<GpuLight> {
        (0..n)
            .map(|i| {
                let (row, col) = (i / 24, i % 24);
                let x = -100.0 + col as f32 * 8.5 + (row % 2) as f32 * 4.0;
                let z = -4.0 - row as f32 * 9.0;
                light([x, 1.0 + (i % 3) as f32 * 1.5, z], 5.0 + (i % 5) as f32 * 2.0)
            })
            .collect()
    }

    /// A point's cluster as the shader finds it (lights_high.wgsl `light_cluster`).
    fn cluster_of(camera: &ClusterCamera, p: [f32; 3]) -> Option<u32> {
        let rel = [p[0] - camera.eye[0], p[1] - camera.eye[1], p[2] - camera.eye[2]];
        let z = dot(rel, camera.forward);
        if z <= 0.0 {
            return None;
        }
        let u = dot(rel, camera.right) / (z * camera.tan_half_fov * camera.aspect);
        let v = dot(rel, camera.up) / (z * camera.tan_half_fov);
        if u.abs() > 1.0 || v.abs() > 1.0 {
            return None;
        }
        let d = camera.depth();
        let s = if z <= d[0] { 0 } else { ((z / d[0]).ln() * d[1]).floor() as u32 + 1 }.min(CLUSTERS[2] - 1);
        let tile = |v: f32, n: u32| (((v + 1.0) * 0.5 * n as f32).floor() as u32).min(n - 1);
        Some((s * CLUSTERS[1] + tile(v, CLUSTERS[1])) * CLUSTERS[0] + tile(u, CLUSTERS[0]))
    }

    #[test]
    fn every_point_a_light_reaches_lists_it() {
        let camera = camera();
        // Near the camera, where clusters list every light that reaches them.
        let lights: Vec<GpuLight> = town(200).into_iter().filter(|l| l.position[2] > -25.0).collect();
        let mut binned = Binned::new();
        binned.bin(&lights, &camera);
        assert_eq!(binned.stats.dropped, 0, "{:?}", binned.stats);
        // Points round each light, inside its radius and in view: their cluster lists it.
        let mut checked = 0;
        for (i, l) in lights.iter().enumerate() {
            for k in 0..64 {
                let a = k as f32 * 2.399;
                let t = (k as f32 + 0.5) / 64.0;
                let (y, s) = (1.0 - 2.0 * t, (1.0 - (1.0 - 2.0 * t).powi(2)).sqrt());
                let r = l.position[3] * 0.97;
                let p = [l.position[0] + r * s * a.cos(), l.position[1] + r * y, l.position[2] + r * s * a.sin()];
                let Some(c) = cluster_of(&camera, p) else { continue };
                let word = binned.words[c as usize];
                let (at, count) = ((word >> 8) as usize, (word & 0xff) as usize);
                assert!(
                    binned.words[at..at + count].contains(&(i as u32)),
                    "light {i} missing from cluster {c} at {p:?}"
                );
                checked += 1;
            }
        }
        assert!(checked > 500, "{checked}");
    }

    #[test]
    fn budgets_hold_for_a_lantern_lit_town() {
        // The town's lights at dusk as the High preset sees them: a few hundred.
        let camera = camera();
        let mut binned = Binned::new();
        binned.bin(&town(480), &camera);
        let s = binned.stats;
        // Only far clusters, crowded, may leave their least important out.
        assert!(s.dropped < s.listings / 10, "{s:?}");
        assert!(s.most as usize <= CLUSTER_LIGHTS, "{s:?}");
        assert!(s.most <= 48, "a cluster's lights are what every pixel in it loops over: {s:?}");
        assert!((s.listings as usize) < CLUSTER_INDICES / 2, "{s:?}");
        // The binning's work: a few dozen cluster tests per light.
        assert!(s.visits < 120 * 480, "{s:?}");
        // The list's memory on the GPU.
        assert!(list_bytes() <= 512 * 1024, "{}", list_bytes());
    }

    #[test]
    fn over_the_budget_every_cluster_keeps_its_most_important() {
        let camera = camera();
        // Lamps crowding round the camera fill the whole view, slice after slice: far more
        // listings than the budget holds.
        let near: Vec<GpuLight> = (0..400)
            .map(|i| {
                let (row, col) = (i / 20, i % 20);
                light([-9.5 + col as f32, 1.0 + (i % 3) as f32, -1.5 - row as f32 * 1.5], 30.0)
            })
            .collect();
        // Then a lamp far down the street, least important of all.
        let mut lights = near;
        lights.push(light([0.0, 2.0, -90.0], 4.0));
        let mut binned = Binned::new();
        binned.bin(&lights, &camera);
        let s = binned.stats;
        assert_eq!(s.listings as usize, CLUSTER_INDICES, "{s:?}");
        assert!(s.dropped > 0, "{s:?}");
        // The far lamp is still listed where it shines: a cluster's cap, not its rank among all.
        let far = (lights.len() - 1) as u32;
        let c = cluster_of(&camera, [0.0, 2.0, -90.0]).expect("in view");
        let word = binned.words[c as usize];
        let (at, count) = ((word >> 8) as usize, (word & 0xff) as usize);
        assert!(binned.words[at..at + count].contains(&far), "{s:?}");
        // Every cluster kept its most important: a prefix of the lights that reach it, in order.
        for w in &binned.words[..CLUSTER_COUNT] {
            let (at, count) = ((w >> 8) as usize, (w & 0xff) as usize);
            assert!(binned.words[at..at + count].windows(2).all(|p| p[0] < p[1]));
        }
    }

    #[test]
    fn the_fill_cap_is_the_largest_that_fits() {
        assert_eq!(fill_cap(&[5, 1, 3, 0], 9), (5, 0));
        assert_eq!(fill_cap(&[5, 1, 3, 0], 6), (2, 1));
        assert_eq!(fill_cap(&[5, 1, 3, 0], 4), (1, 1));
        assert_eq!(fill_cap(&[2, 2], 10), (2, 0));
        assert_eq!(fill_cap(&[4, 4, 4], 0), (0, 0));
    }

    #[test]
    fn a_full_cluster_keeps_its_most_important() {
        let camera = camera();
        // Many lights at one spot: the first (most important) are kept.
        let lights: Vec<GpuLight> = (0..CLUSTER_LIGHTS + 20).map(|_| light([0.0, 2.0, -20.0], 0.5)).collect();
        let mut binned = Binned::new();
        binned.bin(&lights, &camera);
        let c = cluster_of(&camera, [0.0, 2.0, -20.0]).expect("in view");
        let word = binned.words[c as usize];
        let (at, count) = ((word >> 8) as usize, (word & 0xff) as usize);
        assert_eq!(count, CLUSTER_LIGHTS);
        assert_eq!(binned.words[at..at + count], (0..CLUSTER_LIGHTS as u32).collect::<Vec<_>>()[..]);
        assert!(binned.stats.dropped >= 20);
    }

    #[cfg(not(debug_assertions))]
    #[test]
    fn binning_a_town_is_cheap() {
        let camera = camera();
        let lights = town(MAX_CLUSTERED);
        let mut binned = Binned::new();
        binned.bin(&lights, &camera);
        let start = std::time::Instant::now();
        for _ in 0..20 {
            binned.bin(&lights, &camera);
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 / 20.0;
        assert!(ms < 1.5, "binning {} lights took {ms:.3} ms", MAX_CLUSTERED);
    }

    fn gathered(lights: &[(f32, [f32; 3])]) -> Gathered {
        let mut g = Gathered::default();
        for &(i, p) in lights {
            g.lights.push(light(p, 8.0));
            g.importance.push(i);
            g.shadow.push(true);
        }
        g
    }

    #[test]
    fn fallback_keeps_its_lights_until_clearly_outranked_and_fades_them() {
        let mut steady = Steady::default();
        let mut lights: Vec<(f32, [f32; 3])> = (0..10).map(|i| (10.0 - i as f32, [i as f32 * 3.0, 1.0, 0.0])).collect();
        let first = steady.pick(&gathered(&lights), 0.0, true, usize::MAX);
        assert_eq!(first.len(), FALLBACK_LIGHTS);
        assert!(first.iter().all(|l| l.color[0] > 0.99));
        // The ninth draws level with the eighth: nothing changes.
        lights[8].0 = lights[7].0 * 1.2;
        let held = steady.pick(&gathered(&lights), 0.1, false, usize::MAX);
        assert!(held.iter().all(|l| l.position[0] != 24.0 && l.color[0] > 0.99));
        // It clearly outranks it: the eighth fades out while the ninth waits for its slot, then
        // fades in.
        lights[8].0 = lights[7].0 * 2.0;
        let mut t = 0.1;
        let mut seen = Vec::new();
        for _ in 0..60 {
            t += 1.0 / 60.0;
            let now = steady.pick(&gathered(&lights), t, false, usize::MAX);
            assert!(now.len() <= FALLBACK_LIGHTS);
            let of = |x: f32| now.iter().find(|l| l.position[0] == x).map_or(0.0, |l| l.color[0]);
            seen.push((of(21.0), of(24.0)));
        }
        assert!(seen.windows(2).all(|w| w[1].0 <= w[0].0 + 1e-6), "the leaving one only dims: {seen:?}");
        assert!(seen.windows(2).all(|w| w[1].1 >= w[0].1 - 1e-6), "the coming one only brightens: {seen:?}");
        assert!(
            seen.windows(2).all(|w| (w[1].0 - w[0].0).abs() < 0.2 && (w[1].1 - w[0].1).abs() < 0.2),
            "no pops: {seen:?}"
        );
        assert_eq!(seen.last().copied(), Some((0.0, 1.0)));
    }

    #[test]
    fn hero_shadows_stay_with_their_lamps() {
        let mut g = gathered(&[(10.0, [0.0, 3.0, 0.0]), (9.0, [5.0, 3.0, 0.0]), (8.0, [10.0, 3.0, 0.0])]);
        let first = choose_heroes(&mut g, &[], 2, [0.0; 3]);
        assert_eq!(first.iter().map(|h| h.at[0]).collect::<Vec<_>>(), [0.0, 5.0]);
        let mut g = gathered(&[(10.0, [0.0, 3.0, 0.0]), (9.0, [5.0, 3.0, 0.0]), (12.0, [10.0, 3.0, 0.0])]);
        let next = choose_heroes(&mut g, &first, 2, [0.0; 3]);
        assert_eq!(next.iter().map(|h| h.at[0]).collect::<Vec<_>>(), [0.0, 5.0], "not outranked by HOLD");
        assert_eq!(g.lights[0].extra[1], 0.0);
        assert_eq!(g.lights[2].extra[1], -1.0);
    }

    #[test]
    fn hero_shadows_go_to_lamps_that_matter_and_coarsen_with_distance() {
        // One lamp matters far less than the most important: it casts no hero shadow.
        let mut g = gathered(&[(10.0, [0.0, 3.0, 0.0]), (10.0 * HERO_SHARE * 0.5, [5.0, 3.0, 0.0])]);
        assert_eq!(choose_heroes(&mut g, &[], 2, [0.0; 3]).len(), 1);
        // A near lamp's tile is whole; a farther one's never grows, down to the coarsest.
        assert_eq!(hero_scale(8.0, 8.0), 1.0);
        let scales: Vec<f32> = (0..200).map(|d| hero_scale(8.0, d as f32)).collect();
        assert!(scales.windows(2).all(|w| w[1] <= w[0]));
        assert_eq!(scales.last().copied(), Some(HERO_COARSEST));
        let far = choose_heroes(&mut gathered(&[(10.0, [0.0, 3.0, 0.0])]), &[], 1, [500.0, 3.0, 0.0]);
        assert_eq!(far[0].scale, HERO_COARSEST);
    }

    #[test]
    fn hero_shadows_draw_only_what_their_lamp_reaches_and_what_shows() {
        let hero =
            Hero { at: [0.0, 3.0, 0.0], reach: 8.0, scale: 1.0, view_proj: hero_view(&light([0.0, 3.0, 0.0], 8.0)) };
        // Its casters are what its view (visibility.rs) draws.
        let view = crate::visibility::MeshView::local(hero.planes(), hero.at, hero.reach);
        // The spheres a view tests are culling spheres, widened by the sway margin.
        let sway = crate::SWAY_MARGIN;
        // Below the lamp and within its reach: drawn.
        assert!(view.sees([2.0, 0.5, 0.0], 0.5 + sway));
        // Inside the view's wide frustum but past the light's reach: not.
        assert!(!view.sees([20.0, -10.0, 0.0], 0.5 + sway));
        // Within reach, but too small to show from the lamp: by its own size, not the margin's.
        assert!(!view.sees([0.0, -4.0, 0.0], HERO_LEAST * 0.5 * 7.0 + sway));
    }

    #[test]
    fn lamps_fade_with_distance_and_flicker_about_their_light() {
        assert_eq!(distance_fade(10.0, 100.0), 1.0);
        let fades: Vec<f32> = (0..=100).map(|d| distance_fade(d as f32, 100.0)).collect();
        assert!(fades.windows(2).all(|w| w[1] <= w[0] && w[0] - w[1] < 0.05));
        assert_eq!(distance_fade(100.0, 100.0), 0.0);
        let f: Vec<f32> = (0..600).map(|k| flicker(1.0, 7, k as f32 / 60.0)).collect();
        assert!(f.iter().all(|v| (0.8..=1.2).contains(v)));
        assert!(f.iter().any(|v| *v < 0.95) && f.iter().any(|v| *v > 1.05));
        assert_ne!(flicker(1.0, 7, 1.0), flicker(1.0, 8, 1.0));
        assert_eq!(flicker(0.0, 7, 1.0), 1.0);
    }
}

impl Local {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        if let Some(gpu) = &self.gpu {
            walk.texture(crate::GpuUse::Shadows, &gpu.atlas);
            for buffer in [&gpu.uniform, &gpu.lights, &gpu.words] {
                walk.buffer(crate::GpuUse::Frame, buffer);
            }
        }
    }
}
