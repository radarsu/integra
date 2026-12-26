//! The frame the caller hands the renderer: the camera, the instances drawn, models and their
//! poses, and the screen effects of the moment.

use integra_math::view::View;

use super::*;

/// A perspective camera looking from `eye` at `target`, rolled so that `up` points up the
/// picture (as near as it can while looking along the line of sight).
///
/// A `target` within [`Camera::SUBJECT_REACH`] is the picture's subject (a third-person
/// camera's look point, beside the player): foliage near the line from the eye to it, or right
/// at the lens, dissolves, so a camera set down in a tree's crown still sees the subject rather
/// than a screen of leaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub eye: [f32; 3],
    pub target: [f32; 3],
    /// Vertical field of view, in radians.
    pub fov_y: f32,
    pub near: f32,
    pub far: f32,
    /// The view's up, world space, any length: [`Camera::UP`] (world Y) for a level picture; tilted
    /// about the line of sight, it rolls the picture. Looking along it, the renderer picks another
    /// reference.
    pub up: [f32; 3],
}

impl Camera {
    /// World up: the neutral [`Camera::up`], a picture that does not roll.
    pub const UP: [f32; 3] = [0.0, 1.0, 0.0];

    /// How near the target must be to count as the picture's subject, metres: a third-person
    /// camera's look point, not a far point a view of the land is aimed at.
    pub const SUBJECT_REACH: f32 = 12.0;

    /// The picture as the renderer draws it, on a picture `aspect` wide per high
    /// (`integra_math::view`): its axes rolled by [`Camera::up`]; looking along that, or with an
    /// `up` of no usable length (zero, infinite, NaN), about the reference the view picks instead.
    pub fn view(&self, aspect: f32) -> View {
        View::looking(self.eye, self.target, self.up, self.fov_y, aspect)
    }

    /// The picture's axes as the renderer draws it, world space and unit ([`Camera::view`]).
    pub fn axes(&self) -> CameraAxes {
        let View { forward, right, up, .. } = self.view(1.0);
        CameraAxes { forward, right, up }
    }

    /// Where `point` (world space) is on the picture as drawn, `aspect` wide per high: uv from its
    /// top left, y down, and how far in front of the eye; none behind it (`View::project`).
    /// Anything placed over the picture (a pulse at a struck point, a marker) is placed by this.
    pub fn project(&self, point: [f32; 3], aspect: f32) -> Option<([f32; 2], f32)> {
        self.view(aspect).project(point)
    }

    /// The subject, as the view uniform carries it: xyz, and w 1 if it counts.
    pub(crate) fn subject(&self) -> [f32; 4] {
        let [x, y, z] = self.target;
        let reach = [x - self.eye[0], y - self.eye[1], z - self.eye[2]];
        let near = reach.iter().map(|d| d * d).sum::<f32>() < Self::SUBJECT_REACH * Self::SUBJECT_REACH;
        [x, y, z, if near { 1.0 } else { 0.0 }]
    }
}

/// A [`Camera`]'s axes as drawn ([`Camera::axes`]), world space, unit and at right angles:
/// where it looks, the picture's right and its up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraAxes {
    pub forward: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
}

/// One box or sphere to draw.
///
/// A box is the axis-aligned box `center ± half`. A sphere is centred at `center` with radius
/// `half[0]`. `color` is linear RGB albedo. A box can be dressed with a procedural surface
/// ([`Instance::with_pattern`]); spheres ignore it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Instance {
    pub center: [f32; 3],
    pub half: [f32; 3],
    pub color: [f32; 3],
    /// Perceptual roughness 0..1.
    pub roughness: f32,
    /// 0 dielectric .. 1 metal.
    pub metalness: f32,
    /// Emitted light as a multiple of `color` (glows and blooms above about 1).
    pub emissive: f32,
    /// A [`Pattern`] as `u32`.
    pub pattern: u32,
    /// The pattern's module in metres: a stone, a course, a board's width, a rock's fracture.
    pub scale: f32,
    /// 0..1: how rounded and weathered the box's edges and surface are, over its weathering's
    /// own wear (a damaged box: more).
    pub wear: f32,
    /// Its [`Weathering`] ([`Renderer::weathering`]), as [`WeatheringId::index`].
    pub weathering: u32,
    /// Its variation within its material's colour and age: the building's (high 16 bits) and
    /// the piece's (low 16), so that no two houses of one material look alike.
    pub seed: u32,
    /// The height of the ground it stands on (where dirt, damp and sand rise from), metres.
    pub ground: f32,
    /// Its faces' baked light ([`Instance::with_light`]): face `f` (in the order −x, +x, −y,
    /// +y, −z, +z) in the 16 bits of word `f / 2` from bit `16 · (f % 2)`, its occlusion in the
    /// low byte and how much sky it sees in the high byte (255ths). A sphere reads face +y.
    pub light: [u32; 3],
}

impl Instance {
    /// Every face open: no occlusion, all the sky.
    pub const OPEN: [u32; 3] = [u32::MAX; 3];

    /// Its faces' light (`[occlusion, sky]` each 0..1, faces in the order −x, +x, −y, +y, −z,
    /// +z): the occlusion darkens its ambient light everywhere, the sky only where no
    /// irradiance probes speak for it ([`Renderer::add_probes`]).
    pub fn with_light(self, faces: [[f32; 2]; 6]) -> Instance {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        let mut light = [0u32; 3];
        for (f, [occlusion, sky]) in faces.into_iter().enumerate() {
            light[f / 2] |= (q(occlusion) | q(sky) << 8) << (16 * (f % 2));
        }
        Instance { light, ..self }
    }

    /// A matte, non-metallic, non-emitting instance with the default surface ([`Pattern::Grid`]).
    pub fn new(center: [f32; 3], half: [f32; 3], color: [f32; 3]) -> Instance {
        Instance {
            center,
            half,
            color,
            roughness: 0.8,
            metalness: 0.0,
            emissive: 0.0,
            pattern: Pattern::Grid as u32,
            scale: 1.0,
            wear: 0.3,
            weathering: 0,
            seed: 0,
            ground: center[1] - half[1],
            light: Instance::OPEN,
        }
    }

    pub fn with_roughness(self, roughness: f32) -> Instance {
        Instance { roughness, ..self }
    }

    pub fn with_metalness(self, metalness: f32) -> Instance {
        Instance { metalness, ..self }
    }

    pub fn with_emissive(self, emissive: f32) -> Instance {
        Instance { emissive, ..self }
    }

    /// Dress a box with `pattern` whose module is `scale` metres (stones, courses, boards).
    pub fn with_pattern(self, pattern: Pattern, scale: f32) -> Instance {
        Instance { pattern: pattern as u32, scale: scale.max(0.02), ..self }
    }

    /// How rounded and weathered the edges and surface are, 0 (crisp, new) .. 1 (worn), over
    /// what its weathering says.
    pub fn with_wear(self, wear: f32) -> Instance {
        Instance { wear: wear.clamp(0.0, 1.0), ..self }
    }

    /// Weather it as `weathering` says, varied by `seed` ([`Instance::seed`]), from the ground
    /// at height `ground` (by default its own foot).
    pub fn with_weathering(self, weathering: WeatheringId, seed: u32, ground: f32) -> Instance {
        Instance { weathering: weathering.index(), seed, ground, ..self }
    }

    /// Drawn near only: it dissolves into its stand-ins over the frame's [`Handover`].
    pub fn near(self) -> Instance {
        Instance { pattern: self.pattern | INSTANCE_NEAR, ..self }
    }

    /// Whether it is drawn near only ([`Instance::near`]).
    pub(crate) fn drawn_near(&self) -> bool {
        self.pattern & INSTANCE_NEAR != 0
    }

    /// A lamp lit at every hour (a room's): its glow (an emissive of at least 1) is as bright by
    /// day as by night, where a lamp's is dark until [`Lighting::lamps`](crate::Lighting::lamps)
    /// lights it.
    pub fn always_lit(self) -> Instance {
        Instance { pattern: self.pattern | INSTANCE_ALWAYS_LIT, ..self }
    }

    /// Whether it is a pane of glass ([`Pattern::Glass`]): drawn in the glass pass only,
    /// blended over what is opaque, and in no depth view (it casts no shadow).
    pub fn glass(&self) -> bool {
        self.pattern & INSTANCE_PATTERN == Pattern::Glass as u32
    }
}

/// [`Instance::pattern`]'s bits for [`Instance::near`] and [`Instance::always_lit`]; the pattern
/// is in the bits below ([`INSTANCE_PATTERN`]).
pub(crate) const INSTANCE_PATTERN: u32 = 0xff;
pub(crate) const INSTANCE_NEAR: u32 = 1 << 8;
pub(crate) const INSTANCE_ALWAYS_LIT: u32 = 1 << 9;

/// A model uploaded with [`Renderer::upload_model`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModelId(pub(crate) usize);

impl ModelId {
    /// The `index`th model a renderer uploaded: for building frames without one (measuring,
    /// testing). Drawn, an id no renderer handed out panics.
    pub const fn nth(index: usize) -> ModelId {
        ModelId(index)
    }
}

/// What putting a baked model on the GPU takes besides the model itself, made apart from it so
/// it can be made elsewhere (a browser's worker): its surface maps and its grown
/// strands. [`Renderer::upload_prepared`] takes it.
#[derive(Clone, Debug, Default)]
pub struct Prepared {
    /// Base surface maps; semantic mip filtering runs on the GPU during upload.
    pub surface: Option<integra_model::bake::Textures>,
    /// The same maps block-compressed, with their mip chains: uploaded instead of `surface`
    /// where the renderer takes their format ([`Renderer::compressed_formats`]).
    pub compressed: Option<CompressedSurface>,
    /// The groom's strands (none: no strand hair).
    pub strands: Option<integra_model::hair::Strands>,
}

impl Prepared {
    /// From a model's base surface textures (taken) and groom.
    pub fn new(
        textures: Option<integra_model::bake::Textures>,
        groom: Option<&integra_model::hair::Groom>,
    ) -> Prepared {
        Prepared { surface: textures.filter(textures::valid), compressed: None, strands: groom.map(|g| g.strands()) }
    }

    /// What `baked` needs (its textures copied).
    pub fn of(baked: &Baked) -> Prepared {
        Prepared::new(baked.textures.clone(), baked.groom.as_ref())
    }

    /// Bytes this adds on the GPU.
    pub fn bytes(&self) -> u64 {
        let strands = self.strands.as_ref().map_or(0, |s| std::mem::size_of_val(s.points.as_slice()) as u64);
        let compressed = self.compressed.as_ref().map(|c| {
            [&c.base_color, &c.normal, &c.orm].iter().flat_map(|chain| chain.iter()).map(|l| l.len() as u64).sum()
        });
        let surface = || {
            self.surface
                .as_ref()
                .filter(|t| textures::valid(t))
                .map_or(0, |t| textures::mip_bytes(t.width, t.height) * 3)
        };
        compressed.unwrap_or_else(surface) + strands
    }
}

/// One posed model to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelInstance {
    pub model: ModelId,
    /// Model space → world, column-major. Translation, rotation and nonzero scale.
    pub transform: [[f32; 4]; 4],
    /// Skinning transforms, one per bone (rest-pose model space → posed model space, unit
    /// rotations: `integra_model::Pose::skinning_into`), uploaded as they are. Missing bones stay
    /// put. Kept by the caller from frame to frame and handed over by reference ([`Shared`]): a
    /// model drawn as it was last posed hands over the same transforms again, copying nothing.
    pub bones: Shared<integra_model::Rigid>,
    /// Material colour overrides, `(material index, linear RGB)`: team colours, faction palettes,
    /// a character's hair and skin. Textured surfaces and hair (cards and strands), baked to
    /// average the material's colour, are scaled to average the tint instead (keeping their
    /// variation; at most [`MAX_RECOLOR`] times brighter). Held inline: no allocation.
    pub tints: Tints,
    /// The model's cloth vertices posed by a simulation (`integra_model::cloth::ClothState::write`:
    /// model space, one per vertex from the model's `cloth.first_vertex` on), drawn instead of
    /// skinning them. Empty: the cloth is skinned like the rest. Uploaded only when its
    /// [`Shared::stamp`] is not the one this draw slot holds already: cloth simulated less often
    /// than it is drawn, or held still, is not written again.
    pub cloth: Shared<ModelVertex>,
    /// A hit flash over the whole instance (hair included): linear RGB, then how much, 0..1
    /// ([`ModelInstance::NO_FLASH`]: none). The struck surface is pushed towards the colour, most at
    /// its rim and least in its core (a darker heart, so a white flash still reads on a bright
    /// scene), lit by itself so it shows in shade, never all the way to flat colour (at most
    /// `FLASH_MOST_PUSH` in `model.wgsl`, held below full by a test). The game
    /// animates it frame by frame.
    pub flash: [f32; 4],
    /// The share of it dissolved, 0..1 (0: solid, [`ModelInstance::SOLID`]; 1: gone), pixel by
    /// pixel through the ordered dither a static mesh dissolves through
    /// ([`crate::MeshInstance::dissolved`]), in every pass it is drawn in (its shadow and hair
    /// too): what fades a figure in as it appears rather than popping in.
    pub dissolve: f32,
}

impl ModelInstance {
    /// No hit flash.
    pub const NO_FLASH: [f32; 4] = [1.0, 1.0, 1.0, 0.0];
    /// None of it dissolved.
    pub const SOLID: f32 = 0.0;
}

/// Everything to draw this frame.
pub struct Frame<'a> {
    pub camera: Camera,
    /// Static meshes, one batch per mesh (several batches may name the same mesh).
    pub meshes: &'a [MeshBatch<'a>],
    /// Ground cover: blade fields uploaded with [`Renderer::upload_blades`], and how far they
    /// reach ([`Blades::NONE`] for none).
    pub blades: Blades<'a>,
    pub boxes: &'a [Instance],
    /// Retained box sets ([`Renderer::upload_boxes`]) drawn with `boxes`: each view draws what of
    /// each it sees, nothing handed over or uploaded again while they stand (`box_sets`).
    pub box_sets: &'a [crate::BoxSetId],
    pub spheres: &'a [Instance],
    pub models: &'a [ModelInstance],
    /// Soft sprites drawn into the scene (fire, smoke, sparks, flashes, spray, shockwave rings):
    /// depth-tested against it, sorted back to front by the renderer, under the guides. Any order;
    /// `&[]` for none.
    pub particles: &'a [Particle],
    /// Translucent guides over the scene ([`Guides::NONE`] for none).
    pub guides: Guides<'a>,
    /// Fire, smoke, sparks, puddles, local lights and the veil of a cloud the camera is in
    /// ([`Effects::NONE`] for none).
    pub effects: Effects<'a>,
    /// Textured effects: flipbooks, ribbons and shapes from the VFX library ([`Vfx::NONE`] for
    /// none; `vfx.rs`).
    pub vfx: crate::Vfx<'a>,
    pub lighting: Lighting,
    /// Draw ink outlines around models (per material width, see `integra_model` materials).
    pub outlines: bool,
    /// UI drawn over the finished (tone-mapped) frame (`integra_ui::Ui::frame`), sized for
    /// this target.
    pub ui: Option<integra_ui::Paint<'a>>,
    /// Seconds since any fixed moment: animates waves, swaying plants and drifting clouds. Live
    /// frames drift by the wind of each frame between (`carried.rs`); stills at the same time are
    /// the same image.
    pub time: f32,
    /// Wind over the ground (x, z), metres per second: how plants sway, which way waves and
    /// clouds drift. About 2–4 is a breeze, 8 a strong wind.
    pub wind: [f32; 2],
    /// The impression of speed laid over the finished picture ([`Speed::NONE`] for a still view).
    pub speed: Speed,
    /// A tint engulfing the picture from the rim ([`Engulf::NONE`] for none).
    pub engulf: Engulf,
    /// Time slowed, laid over the finished picture ([`Slow::NONE`] for none).
    pub slow: Slow,
    /// Blows landing, drawn where they land on screen ([`ImpactPulse::NONE`] for none).
    pub impacts: [ImpactPulse; 2],
    /// Being struck from off to one side, along the rim on that side ([`EdgePulse::NONE`] for
    /// none).
    pub edge: EdgePulse,
    /// The weather: rain or snow falling around the camera, wet or snowed-on surfaces, a
    /// lightning flash ([`Weather::NONE`] for a fair day).
    pub weather: Weather,
    /// How the camera takes the light: the eye's adaptation, depth of field ([`Lens::PLAY`] in
    /// play).
    pub lens: Lens,
    /// Where what is drawn near hands over to its stand-ins drawn far ([`Handover::NONE`] for
    /// nowhere).
    pub handover: Handover,
    /// The way kept clear to the picture's subject ([`Clearing::NONE`] for none).
    pub clearing: Clearing,
    /// The caller's numbers for what it drew, for the tags image ([`Settings::tags`],
    /// [`Renderer::read_tags`]; [`Tags::NONE`] for none).
    pub tags: Tags<'a>,
}

/// The caller's number for what it drew, for the tags image ([`Settings::tags`]): 0 is untagged.
/// What a number means is the caller's; the renderer only reports which pixels show it
/// ([`Renderer::read_tags`], [`TagImage`]).
#[derive(Clone, Copy, Debug)]
pub struct Tags<'a> {
    /// One per [`Frame::models`] entry, or empty (none tagged). Missing entries are 0.
    pub models: &'a [u32],
    /// One per [`Frame::guides`]' `vertices` entry, or empty. Missing entries are 0; a guide's
    /// triangle takes its first vertex's tag.
    pub guides: &'a [u32],
}

impl Tags<'_> {
    /// Nothing tagged.
    pub const NONE: Tags<'static> = Tags { models: &[], guides: &[] };
}

/// The way kept clear from the camera to what the picture is of (a third-person camera's own
/// figure): a capsule from the eye to `toward`, `radius` metres round the line between them. An
/// instance that gives way ([`MeshInstance::giving_way`](crate::MeshInstance::giving_way): a
/// trunk, a pole, a prop; the caller says which) dissolves in it, pixel by pixel through the
/// ordered dither everything dissolves through, most of the way (`GIVES_WAY_MOST` in
/// `static_mesh.wgsl`: a faint screen of it stays, so it is still seen to stand there) near the
/// line and not at all from `radius` on, in the camera's view only: it still casts its shadow.
/// Nothing gives way from a little before `toward` on (what stands beside or behind the subject
/// hides nothing of it). A share of each pixel's place, not of time: what slides into the capsule
/// thins out as it comes and fills in as it leaves, with nothing to animate. Everything else is
/// drawn as it is (the ground, a building's walls: what a camera rig keeps out of, not what it
/// looks through).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clearing {
    /// The far end of the capsule, world space: the subject (its chest, say).
    pub toward: [f32; 3],
    /// How far round the line instances give way, metres (0: nothing does).
    pub radius: f32,
}

impl Clearing {
    /// Nothing gives way.
    pub const NONE: Clearing = Clearing { toward: [0.0; 3], radius: 0.0 };

    /// As the scene uniform carries it: the far end, then the radius (0 where anything is not
    /// finite).
    pub(crate) fn uniform(&self) -> [f32; 4] {
        let [x, y, z] = self.toward;
        if !(self.radius.is_finite() && self.radius > 0.0 && self.toward.iter().all(|v| v.is_finite())) {
            return [0.0; 4];
        }
        [x, y, z, self.radius]
    }
}

impl Default for Clearing {
    fn default() -> Clearing {
        Clearing::NONE
    }
}

/// A band of distance from the camera (on the ground, metres) over which what is drawn near
/// dissolves, pixel by pixel through an ordered dither, into stand-ins drawn for it from far off
/// (a town's chunks into their proxies, a plant into its impostor), so nothing pops where one
/// takes over from the other. A box is drawn near with [`Instance::near`], a built vertex with
/// [`BuiltVertex::near`]; a stand-in with [`BuiltVertex::stand_in`]. Near ones are gone beyond
/// `to`, stand-ins nearer than `from`; everything else is drawn wherever it is. Between the two,
/// each pixel is one or the other, never both, the stand-ins' share growing with distance: the
/// caller draws both for what lies in the band.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handover {
    pub from: f32,
    pub to: f32,
}

impl Handover {
    /// No band: what is drawn near is drawn wherever it is, and so are stand-ins.
    pub const NONE: Handover = Handover { from: 0.0, to: 0.0 };

    /// The share of stand-ins at `distance` (on the ground): 0 nearer than `from`, 1 beyond `to`.
    pub fn share(&self, distance: f32) -> f32 {
        if self.to <= 0.0 {
            return 0.0;
        }
        ((distance - self.from) / (self.to - self.from).max(1e-3)).clamp(0.0, 1.0)
    }
}

/// The weather over the whole frame: what falls around the camera, how wet or snowed-on what is
/// out in it looks, and lightning lighting it all for a moment. The game decides how much; the
/// renderer only draws it. All of it costs nothing at 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weather {
    /// Rain falling around the camera, 0..1 (1: a downpour): thin streaks lit by the scene,
    /// slanted by [`Frame::wind`].
    pub rain: f32,
    /// Snow falling, 0..1: soft flakes drifting and tumbling in the wind.
    pub snow: f32,
    /// How wet what is out in it looks, 0..1: darker, glossier ground, rock, bark, boxes; a sheen
    /// on flat ground; rain rings on water (lakes and puddle patches) while `rain` > 0.
    pub wetness: f32,
    /// How much snow lies on what faces up and sees the sky, 0..1: ground, rocks, roofs and box
    /// tops, branches and leaf cards, grass blades (whitened, a little flattened).
    pub cover: f32,
    /// A lightning flash, 0..1: sky, clouds and everything under them lit cold white for a
    /// moment (the caller animates it frame by frame).
    pub flash: f32,
}

impl Weather {
    pub const NONE: Weather = Weather { rain: 0.0, snow: 0.0, wetness: 0.0, cover: 0.0, flash: 0.0 };
}

impl Default for Weather {
    fn default() -> Weather {
        Weather::NONE
    }
}

/// A tint engulfing the picture, drawn over the whole of it by the final composite. It closes in
/// from the rim (at a little only the corners and the rim, at 1 all of it); where it holds, what
/// was bright turns `tint` (the brightest a little paler) and what was dark turns black, the
/// picture ripples and swirls slowly round its centre (more towards the rim, breathing) and faint
/// rings drift outward through it. A ripple can go out from the centre, bending the picture with a
/// thin bright edge; and its release spreads from the centre, the plain picture back inside a thin
/// bright front. The game decides when and how much (and draws anything of its own over it, in
/// its UI); the renderer only draws it. All of it scales to nothing at 0, at no cost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Engulf {
    /// How far it has closed in from the rim, 0..1 (1: the whole picture).
    pub amount: f32,
    /// How far its release has spread from the centre, 0..1 (0: not at all; 1: gone): inside, the
    /// plain picture is back.
    pub release: f32,
    /// A ripple going out from the centre, 0..1 of its way (0: none).
    pub ripple: f32,
    /// The colour the light turns (linear RGB); what was dark turns black.
    pub tint: [f32; 3],
}

impl Engulf {
    pub const NONE: Engulf = Engulf { amount: 0.0, release: 0.0, ripple: 0.0, tint: [1.0, 1.0, 1.0] };
}

impl Default for Engulf {
    fn default() -> Engulf {
        Engulf::NONE
    }
}

/// Time slowed, drawn over the whole picture by the final composite, in colour (never drained to
/// grey): the shadows lean into `tint`, the rim glows with it, breathing, and is pulled softly
/// towards the centre (a blur that leaves the middle sharp) with a slight fringe of colour, faint
/// rings of `tint` drift in from the rim, and a ripple can go out from the centre, bending the
/// picture with a thin bright edge. The middle keeps its colours. The game decides when and how
/// much; the renderer only draws it. All of it scales to nothing at 0, at no cost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slow {
    /// How slow it feels, 0..1.
    pub amount: f32,
    /// A ripple going out from the centre, 0..1 of its way (0: none)...
    pub ripple: f32,
    /// ...and how hard it bends the picture and glints, 0..1.
    pub ripple_strength: f32,
    /// The colour the shadows lean into and the rim glows with (linear RGB).
    pub tint: [f32; 3],
}

impl Slow {
    pub const NONE: Slow = Slow { amount: 0.0, ripple: 0.0, ripple_strength: 1.0, tint: [1.0, 1.0, 1.0] };
}

impl Default for Slow {
    fn default() -> Slow {
        Slow::NONE
    }
}

/// A blow landing, drawn by the final composite around a point on screen: the picture there
/// brightens and takes on `tint`, falling off softly over `radius`; a thin ring ripples out from
/// the point, bending the picture like a lens (most at its front) with a faint bright edge; and
/// colours split apart radially from the point. Short-lived: the game animates every field frame
/// by frame (the ring's progress, the amount dying away); the renderer only draws it. Nothing is
/// drawn, at no cost, at an amount of 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpactPulse {
    /// Where the blow lands on screen: 0..1 from the top left (y down, as [`Speed::focus`]).
    pub at: [f32; 2],
    /// How far it reaches, as a fraction of the screen's height.
    pub radius: f32,
    /// How strong it is, 0..1 (0: off).
    pub amount: f32,
    /// The colour the picture takes on around it (linear RGB).
    pub tint: [f32; 3],
    /// The ring ripple's progress out from `at` to `radius`, 0..1 (0 and 1: no ring).
    pub ring: f32,
    /// How far colours split apart radially around it, 0..1.
    pub chroma: f32,
}

impl ImpactPulse {
    pub const NONE: ImpactPulse =
        ImpactPulse { at: [0.5, 0.5], radius: 0.0, amount: 0.0, tint: [1.0, 1.0, 1.0], ring: 0.0, chroma: 0.0 };

    pub(crate) fn on(&self) -> bool {
        self.amount.is_finite() && self.amount > 0.0 && self.radius.is_finite() && self.radius > 0.0
    }

    /// As the post uniform carries it: [at, radius, amount], [tint, ring]; then the chroma.
    pub(crate) fn uniform(&self) -> ([f32; 4], [f32; 4], f32) {
        if !self.on() || !self.at.iter().chain(&self.tint).chain([&self.ring, &self.chroma]).all(|v| v.is_finite()) {
            return ([0.5, 0.5, 0.0, 0.0], [0.0; 4], 0.0);
        }
        let t = self.tint.map(|c| c.max(0.0));
        (
            [self.at[0], self.at[1], self.radius, self.amount.min(1.0)],
            [t[0], t[1], t[2], self.ring.clamp(0.0, 1.0)],
            self.chroma.clamp(0.0, 1.0),
        )
    }
}

impl Default for ImpactPulse {
    fn default() -> ImpactPulse {
        ImpactPulse::NONE
    }
}

/// Being struck from off to one side, drawn by the final composite: a soft arc hugging the rim of
/// the picture on the side the blow came from (as far round as `EDGE_ARC_FROM` and `EDGE_ARC_TO`
/// in `post.wgsl` reach), darkening it
/// towards `tint`, fading towards the centre. The game animates `amount`; nothing is drawn, at no
/// cost, at 0 or with no direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgePulse {
    /// Towards where the blow came from, on screen (x right, y down; any length, zero: off).
    pub direction: [f32; 2],
    /// How strong it is, 0..1.
    pub amount: f32,
    /// The colour of the arc (linear RGB).
    pub tint: [f32; 3],
}

impl EdgePulse {
    pub const NONE: EdgePulse = EdgePulse { direction: [0.0, 0.0], amount: 0.0, tint: [1.0, 1.0, 1.0] };

    /// As the post uniform carries it: [unit direction, amount], [tint].
    pub(crate) fn uniform(&self) -> ([f32; 4], [f32; 4]) {
        let [x, y] = self.direction;
        let length = (x * x + y * y).sqrt();
        if !(length > 1e-6 && length.is_finite() && self.amount.is_finite() && self.amount > 0.0)
            || !self.tint.iter().all(|c| c.is_finite())
        {
            return ([0.0; 4], [0.0; 4]);
        }
        let t = self.tint.map(|c| c.max(0.0));
        ([x / length, y / length, self.amount.min(1.0), 0.0], [t[0], t[1], t[2], 0.0])
    }
}

impl Default for EdgePulse {
    fn default() -> EdgePulse {
        EdgePulse::NONE
    }
}

/// An impression of speed, drawn over the whole picture by the final composite: the view streams
/// away from where the motion heads (a radial blur that leaves that point, and what is near it,
/// sharp), colours fringe apart towards the edges, the rim darkens, and speed lines streak in
/// from the edges. The game decides how much from how its camera moves; the renderer only draws
/// it. All of it scales to nothing at 0, at no cost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speed {
    /// How fast it feels, 0..1: the blur's reach, the fringes, the darker rim.
    pub amount: f32,
    /// Where on screen the motion heads (0..1 from the top left; may lie off screen): the point
    /// the view streams away from.
    pub focus: [f32; 2],
    /// The point kept sharp (0..1 from the top left): the character the camera follows. The
    /// streaming grows with the distance from it, so moving across the view (the focus off to
    /// one side) never smears the character.
    pub keep: [f32; 2],
    /// Speed lines, 0..1.
    pub lines: f32,
    /// A jolt (a burst of acceleration, an impact), 0..1: for a moment the fringes split wide and
    /// the rim flashes in `tint`.
    pub flash: f32,
    /// The colour of the lines and the flash (linear RGB).
    pub tint: [f32; 3],
}

impl Speed {
    pub const NONE: Speed =
        Speed { amount: 0.0, focus: [0.5, 0.5], keep: [0.5, 0.5], lines: 0.0, flash: 0.0, tint: [1.0, 1.0, 1.0] };
}

impl Default for Speed {
    fn default() -> Speed {
        Speed::NONE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Mat4;

    /// What `Camera::project` says of a point is where the renderer's own view and projection put
    /// it, rolled or not, and looking straight down along `up`.
    #[test]
    fn a_projected_point_lands_where_the_renderer_draws_it() {
        let aspect = 16.0 / 9.0;
        for (target, up) in
            [([0.0, 1.0, 0.0], Camera::UP), ([1.0, 1.5, -2.0], [0.4, 1.0, -0.2]), ([0.0, -4.0, 8.0], Camera::UP)]
        {
            let camera = Camera { eye: [0.0, 2.0, 8.0], target, fov_y: 1.1, near: 0.1, far: 100.0, up };
            let view = Mat4::look_at(camera.eye, camera.target, camera.axes().up);
            let clip = Mat4::perspective(camera.fov_y, aspect, camera.near, camera.far).mul(&view);
            for point in [[0.3, 1.2, -1.0], [-2.0, 0.5, 1.0], [1.5, -1.0, -6.0]] {
                let c: [f32; 4] =
                    std::array::from_fn(|r| (0..3).map(|k| clip.0[k][r] * point[k]).sum::<f32>() + clip.0[3][r]);
                let (at, depth) = camera.project(point, aspect).expect("in front");
                let drawn = [0.5 + 0.5 * c[0] / c[3], 0.5 - 0.5 * c[1] / c[3]];
                assert!((at[0] - drawn[0]).abs() < 1e-4 && (at[1] - drawn[1]).abs() < 1e-4, "{at:?} {drawn:?}");
                assert!((depth - c[3]).abs() < 1e-3, "depth along the view: {depth} {}", c[3]);
            }
        }
        let camera =
            Camera { eye: [0.0; 3], target: [0.0, 0.0, -1.0], fov_y: 1.0, near: 0.1, far: 10.0, up: Camera::UP };
        assert!(camera.project([0.0, 0.0, 1.0], aspect).is_none(), "behind the eye");
    }
}
