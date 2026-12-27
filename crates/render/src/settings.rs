//! What the renderer draws and at what cost ([`Settings`]): the presets and knobs a caller picks.

use super::*;

/// Quality switches; [`Renderer::settings`] starts from what the adapter handles well.
///
/// Quality settings: what a renderer is built with ([`Renderer::new`]) and changed to
/// ([`Renderer::change_settings`]). Every optional feature switched off costs nothing: no
/// pipeline, no target, no pass ([`Renderer::footprint`]). [`Settings::default`] is everything at
/// its best; what the adapter cannot do is switched off when they are applied.
///
/// With the `serde` feature they are read and written by their names in camelCase
/// (`shadowResolution`, its enums' values `"off"`, `"half"`, `"marched"`, ...), what is left out
/// read as [`Settings::default`] has it. The techniques being measured ([`SWITCHES`]) are no
/// setting anyone keeps: switched by an address ([`Settings::with_switches`]), never written, and
/// read as on.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "camelCase", default))]
pub struct Settings {
    /// 4× multisampling, where the adapter supports it.
    pub msaa: bool,
    pub shadows: bool,
    /// Size of each shadow cascade's square map, texels.
    pub shadow_resolution: u32,
    /// Shadow cascades, 1 to 4.
    pub cascades: u32,
    /// How far from the camera the sun's shadows reach, metres: the cascades are spread over it
    /// (a scene may ask for less, [`Lighting::shadow_distance`]).
    pub shadow_distance: f32,
    /// What static casters write into the sun's cascades and the hero shadows is kept from frame
    /// to frame and drawn again only when it changes; what moves is drawn over it every frame
    /// (`shadow_cache.rs`). Needs `shadows`.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub shadow_cache: bool,
    /// Each cascade keeps its projection while the camera's view stays inside it, and one nearly
    /// out of room is re-centred early on a frame no other moves (`shadow.rs`, *Holding*): the
    /// cascades move, and so are drawn again, far less often.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub shadow_stagger: bool,
    /// Models skinned once a frame in a compute pass, every pass that draws them reading the
    /// skinned vertices (`High` only, `skinning.rs`); else each pass skins them again in its
    /// vertex shader.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub compute_skinning: bool,
    /// The VFX's emitters (`VfxEmitter`) expanded into sprites in a compute pass (`High` only,
    /// `vfx_emit.rs`); else on the CPU, as every sprite is handed over.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub vfx_compute: bool,
    /// Static meshes' vertices uploaded packed: octahedral normals, 8-bit sRGB colours, half
    /// floats where their ranges allow (`static_mesh.rs`, *Vertex formats*); else every attribute
    /// 32-bit. Read when the renderer is built ([`Renderer::new`]) and kept for its life, since
    /// every mesh is uploaded in its format: [`Renderer::change_settings`] leaves it as built.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub packed_vertices: bool,
    /// The ground's, the foliage's and solid scans' depth drawn first in the scene pass, their colour after it
    /// at equal depth (`Pass::DepthFirst`): the dearest surfaces to shade are then shaded once
    /// a sample, the front leaf of a crown and none of the ground it hides, and whatever they
    /// hide is not shaded at all. The leaves' colour writes no depth over it: a shader that
    /// discards (the gaps between leaves) and writes depth is depth-tested only after it has run,
    /// so every hidden leaf would be lit and thrown away. The picture is the same either way.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub depth_first: bool,
    /// The map's ground shaded once into windows round the eye and read from there, except close by
    /// ([`Renderer::upload_land`], ground_cache.rs: about 150 MB). `High` only, never on the Flat path;
    /// stills shade it all.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub ground_cache: bool,
    /// Contact shadows: a short march towards the sun through the prepass's depth, so what is
    /// too small or too near its receiver for the shadow maps (set dressing, eaves, a foot on the
    /// ground) still grounds itself (`High` only; needs `shadows` and float targets).
    pub contact_shadows: bool,
    /// The sun's shadows soften with the distance to what casts them, as a disc of light's do: sharp
    /// where a post meets the ground, wide under a high eave (`High` only; needs `shadows`). Off,
    /// every shadow's edge is as soft as every other's (shadows_soft.wgsl, shadows_hard.wgsl).
    pub soft_shadows: bool,
    /// Screen-space ambient occlusion (needs float render targets).
    pub ambient_occlusion: bool,
    /// Light bounced between what is on screen: the last frame's picture gathered over each point's
    /// hemisphere, with the ambient occlusion worked out in the same march (`High` only; needs
    /// float targets, never on the Flat path): `screen_light.rs`. Off, occlusion.wgsl draws the occlusion alone.
    pub bounce: ScreenDetail,
    /// Reflections of what is on screen in every glossy surface, a ray marched through the
    /// prepass's depth into the last frame's picture where the surface is lit, the sky's
    /// environment where it finds nothing (`High` only; needs float targets, never on the Flat
    /// path): `screen_light.rs`. Water has its own ([`Settings::reflections`]).
    pub surface_reflections: ScreenDetail,
    /// The sky and its clouds (or the panorama that stands for them) captured into an HDR
    /// environment map, prefiltered for every roughness: what surfaces reflect of it (`High`
    /// only, never on the Flat path): `environment.rs`. Off, a sharp sky blended towards its
    /// diffuse light.
    pub environment: bool,
    /// Fine relief and wear in the shading of surfaces that have no maps of their own (plain
    /// meshes, boxes), or are seen closer than their maps reach (a texel over more than a pixel):
    /// grain, pores and scuffs in their normals and roughness (never on the Flat path).
    pub surface_detail: bool,
    /// The camera's view of static meshes culled behind what the prepass drew (`High` only: its
    /// culling runs on the GPU). Requests a prepass only for sets actually culled on the GPU.
    pub occlusion_culling: bool,
    /// The irradiance probes' indirect light ([`Renderer::add_probes`], `High` only).
    pub probes: bool,
    /// Bloom (needs float render targets).
    pub bloom: bool,
    /// Sub-pixel-jittered frames averaged by [`Renderer::render_image`].
    pub image_samples: u32,
    /// Light shafts in mist and haze (`High` only; needs `shadows`).
    pub volumetrics: Volumetrics,
    /// The scene's resolution as a share of the output's, per side: below 1 it is drawn smaller
    /// and upscaled, above 1 drawn larger and averaged down (see the crate documentation).
    pub render_scale: f32,
    /// How strongly a picture drawn at another resolution is sharpened (0 none, 1 the most). At
    /// 0 a smaller picture is stretched by the composite's own sampling: no upscale, no sharpen.
    /// Under [`Settings::temporal`] the resolve upscales, and what it softened is sharpened again.
    pub sharpen: f32,
    /// Temporal anti-aliasing and upscaling (`temporal.rs`): the scene drawn at the render scale
    /// without multisampling, its sample moved within the pixel every frame, and each frame
    /// blended at the output's size into what the frames before it left there, reprojected by
    /// depth and the camera's move (and by their own motion, what moves by itself). `High` only,
    /// with float targets, never on the Flat path: elsewhere multisampling stands in for it (on a
    /// device that cannot draw it, at a render scale of 1 at least).
    /// Stills ([`Renderer::render_image`]) and insets draw as without it. On, multisampling is
    /// off.
    pub temporal: bool,
    /// How long the shutter stays open, as a share of the time between two frames of film (24 a
    /// second), 0 to 1: what moves across the picture blurs along its way (`motion_blur.rs`). 0: no
    /// blur and nothing drawn for it. Only under [`Settings::temporal`], whose motion it reads.
    pub motion_blur: f32,
    /// Each part of the picture is exposed by its own light too, while the eye adapts
    /// ([`auto_exposure`](Settings::auto_exposure), `High`): the shade is lifted and the bright sky held
    /// back towards the picture's mean (a bilateral grid of the scene's luminance, post.rs).
    pub local_exposure: bool,
    /// How strong the film's grain is, 0 to 1 (0: none): finest in the mid-tones, gone in the
    /// highlights (never on the Flat path).
    pub grain: f32,
    /// The eye adapts to the scene (see [`Lens::exposure`]). Kept as asked; only `High` meters,
    /// so elsewhere it changes nothing.
    pub auto_exposure: bool,
    /// How exposed light is mapped to the display. Defaults to [`ToneMapping::AgX`].
    pub tone_mapping: ToneMapping,
    /// How far from the camera local lights light anything, metres: they fade out over the last
    /// part of it (lights.rs).
    pub lamp_distance: f32,
    /// The most local lights a frame shades, the most important first (at most the tier's own
    /// cap: `lights.rs`).
    pub lights: u32,
    /// Lamps casting a hero shadow, at most [`HERO_SHADOWS`] (`High` only; 0: none).
    pub hero_shadows: u32,
    /// Screen-space reflections, refraction and caustics on water (`High` only; needs float
    /// targets): see `water.rs`. Off, water is blended over the scene as at `Fallback`.
    pub reflections: Reflections,
    /// How the sky's clouds are drawn ([`CloudDetail`]).
    pub clouds: CloudDetail,
    /// The sky's marched clouds drawn at half resolution, a quarter of their pixels marched each
    /// frame and the rest carried over from the frame before, moved with the camera's turn
    /// (`clouds.rs`). `High` only, with marched clouds and float targets; never on the Flat path.
    /// Stills march every pixel as without it.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub cloud_reuse: bool,
    /// The share of rain streaks and snowflakes drawn, 0 to 1. At 0 none fall, and neither the
    /// shelter map nor the weather's pipelines exist; above, the shelter map is made only once a
    /// frame's weather first has rain or snow falling or lying.
    pub weather: f32,
    /// The share of a groom's strands drawn, 0 to 1 (at 0 no strand pipeline exists). Below
    /// [`STRAND_SHADOW_SHARE`] strands cast no shadow.
    pub strands: f32,
    /// The most particles (soft sprites) a frame draws, the nearest kept.
    pub particles: u32,
    /// The most screens' worth of soft sprites (particles, then effect particles) a frame blends,
    /// each weighted by how dear its sprite is to shade: past it, sprites alike are thinned and
    /// those kept stand in for them (`fill.rs`). What is hidden behind thick smoke is never drawn,
    /// whatever this is.
    pub fill: f32,
    /// How finely particles and effects are drawn ([`EffectDetail`]).
    pub effects: EffectDetail,
    /// Where the heavy soft sprites (the VFX's flipbooks: smoke, fire, explosions) are drawn: at
    /// the scene's resolution, or at half of it per side and laid back over the scene
    /// (`soft_half.rs`). Volumes are marched at half resolution either way. At `Fallback`, only without multisampling (else full).
    pub vfx_resolution: VfxResolution,
    /// VFX that bend the light of what is behind them (heat haze, shockwaves, warps: `High`
    /// only; needs float targets, never on the Flat path): `distortion.rs`. Off, distortions are
    /// left out of the frame.
    pub distortion: bool,
    /// Whether the VFX's volumes (bodies of gas marched through per pixel: a burst's heart, a
    /// breath of fire, lit smoke) are drawn, and how finely ([`VolumeDetail`]: `High` only, never
    /// on the Flat path): `volume.rs`. Off, volumes are left out of the frame.
    pub vfx_volumes: VolumeDetail,
    /// The longest side of a model's surface textures, texels: larger maps lose their top mip
    /// levels at upload.
    pub texture_size: u32,
    /// The side of the VFX library's layers (flipbooks, masks), texels: larger ones lose their top
    /// levels at upload (`vfx.rs`), at most [`Settings::texture_size`]. The baked layers are 2048
    /// a side, each with a 1024 and a 512 copy: the game fetches the 2048 at its `max` preset, the
    /// 1024 at `high` and the 512 below (each a quarter of the memory of the one above).
    pub vfx_texture_size: u32,
    /// Passes timed on the GPU with timestamp queries, where the adapter has them
    /// ([`Renderer::gpu_timings`]).
    pub gpu_timing: bool,
    /// The Flat path, for the weakest devices: the scene graded and tone-mapped as it is drawn
    /// and written to an 8-bit display target (the output itself where it can be, and no
    /// composite unless a screen effect is on), lit by the sun, the sky's diffuse light, baked
    /// occlusion and the few local lights, plainly dressed and never weathered. No float
    /// target: it switches off what needs one (ambient occlusion, contact shadows, occlusion
    /// culling, probes, bloom, volumetrics, reflections, the eye adapting).
    pub flat: bool,
    /// The tags image: which tagged model or guide ([`Frame::tags`]) each pixel of the scene
    /// shows, drawn in a pass of its own after the scene's and read back with
    /// [`Renderer::read_tags`] (`tags.rs`). Tooling (headless replays and captures reporting what
    /// is on screen), never a player's: `High` only, off by default.
    pub tags: bool,
    /// The picture's layers: the world as drawn before the UI went on and the UI alone over
    /// transparent, kept by [`Renderer::draw`] for [`Renderer::read_world`] and
    /// [`Renderer::read_ui`] (`layers.rs`). Image (headless) renderers only (ignored on a
    /// surface); off by default.
    pub layers: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            msaa: true,
            shadows: true,
            shadow_resolution: 2048,
            cascades: 4,
            shadow_distance: DEFAULT_SHADOW_DISTANCE,
            shadow_cache: true,
            shadow_stagger: true,
            compute_skinning: true,
            vfx_compute: true,
            packed_vertices: true,
            depth_first: true,
            ground_cache: true,
            contact_shadows: true,
            soft_shadows: true,
            ambient_occlusion: true,
            bounce: ScreenDetail::High,
            surface_reflections: ScreenDetail::High,
            environment: true,
            surface_detail: true,
            occlusion_culling: true,
            probes: true,
            bloom: true,
            image_samples: 8,
            volumetrics: Volumetrics::Full,
            render_scale: 1.0,
            sharpen: DEFAULT_SHARPEN,
            temporal: false,
            motion_blur: 0.0,
            grain: 0.0,
            local_exposure: false,
            auto_exposure: true,
            tone_mapping: ToneMapping::AgX,
            lamp_distance: DEFAULT_LAMP_DISTANCE,
            lights: u32::MAX,
            hero_shadows: 0,
            reflections: Reflections::Full,
            clouds: CloudDetail::Marched,
            cloud_reuse: true,
            weather: 1.0,
            strands: 1.0,
            particles: u32::MAX,
            fill: DEFAULT_FILL,
            effects: EffectDetail::Full,
            distortion: true,
            vfx_volumes: VolumeDetail::Full,
            vfx_resolution: VfxResolution::Full,
            texture_size: u32::MAX,
            vfx_texture_size: u32::MAX,
            gpu_timing: true,
            flat: false,
            tags: false,
            layers: false,
        }
    }
}

/// The switches of techniques being measured, by the names [`Settings::with_switches`] reads.
pub const SWITCHES: &[&str] = &[
    "shadow_cache",
    "shadow_stagger",
    "compute_skinning",
    "vfx_compute",
    "cloud_reuse",
    "packed_vertices",
    "depth_first",
    "ground_cache",
];

impl Settings {
    /// These settings with the techniques being measured switched as `query` says: `name=on` or
    /// `name=off` (also `1`/`0`, `true`/`false`) for each name of [`SWITCHES`], pairs joined by
    /// `&` as in a URL's query string (a leading `?` is skipped); every other pair is ignored.
    /// What a client reads from its page's address, so a technique can be timed on and off
    /// without a rebuild.
    pub fn with_switches(mut self, query: &str) -> Settings {
        for pair in query.trim_start_matches('?').split('&') {
            let Some((name, value)) = pair.split_once('=') else { continue };
            let on = match value {
                "on" | "1" | "true" => true,
                "off" | "0" | "false" => false,
                _ => continue,
            };
            match name {
                "shadow_cache" => self.shadow_cache = on,
                "shadow_stagger" => self.shadow_stagger = on,
                "compute_skinning" => self.compute_skinning = on,
                "vfx_compute" => self.vfx_compute = on,
                "cloud_reuse" => self.cloud_reuse = on,
                "packed_vertices" => self.packed_vertices = on,
                "depth_first" => self.depth_first = on,
                "ground_cache" => self.ground_cache = on,
                _ => {}
            }
        }
        self
    }

    /// These settings with the techniques being measured ([`SWITCHES`]) switched as `other` has
    /// them.
    pub fn switched_as(self, other: &Settings) -> Settings {
        Settings {
            shadow_cache: other.shadow_cache,
            shadow_stagger: other.shadow_stagger,
            compute_skinning: other.compute_skinning,
            vfx_compute: other.vfx_compute,
            cloud_reuse: other.cloud_reuse,
            packed_vertices: other.packed_vertices,
            depth_first: other.depth_first,
            ground_cache: other.ground_cache,
            ..self
        }
    }

    /// The switches of [`SWITCHES`] as these settings have them, in its order.
    pub fn switches(&self) -> Vec<(&'static str, bool)> {
        SWITCHES.iter().map(|&name| (name, self.switch(name))).collect()
    }

    fn switch(&self, name: &str) -> bool {
        match name {
            "shadow_cache" => self.shadow_cache,
            "shadow_stagger" => self.shadow_stagger,
            "compute_skinning" => self.compute_skinning,
            "vfx_compute" => self.vfx_compute,
            "cloud_reuse" => self.cloud_reuse,
            "packed_vertices" => self.packed_vertices,
            "depth_first" => self.depth_first,
            "ground_cache" => self.ground_cache,
            _ => unreachable!("not a switch: {name}"),
        }
    }

    /// These settings with what the adapter cannot do switched off and every value in range.
    pub(crate) fn clamped(mut self, caps: Capabilities, max_dimension: u32) -> Settings {
        let high = caps.tier >= Tier::High;
        self.msaa &= caps.msaa4;
        self.ambient_occlusion &= caps.float;
        self.bloom &= caps.float;
        self.cascades = self.cascades.clamp(1, 4);
        self.shadow_distance = self.shadow_distance.max(MIN_SHADOW_DISTANCE);
        self.shadow_cache &= self.shadows;
        self.contact_shadows &= high && caps.float;
        self.soft_shadows &= high && self.shadows && !self.flat;
        self.environment &= high && !self.flat;
        self.surface_detail &= !self.flat;
        if !(high && caps.float) || self.flat {
            (self.bounce, self.surface_reflections) = (ScreenDetail::Off, ScreenDetail::Off);
        }
        self.occlusion_culling &= high;
        self.compute_skinning &= high;
        self.vfx_compute &= high;
        self.ground_cache &= high && !self.flat;
        self.probes &= high;
        // Tooling, written for `High` only (tags.wgsl is in no `Fallback` module).
        self.tags &= high;
        if self.flat {
            (self.ambient_occlusion, self.contact_shadows, self.occlusion_culling) = (false, false, false);
            (self.probes, self.bloom, self.auto_exposure) = (false, false, false);
            self.volumetrics = Volumetrics::Off;
            self.reflections = Reflections::Off;
        }
        self.cloud_reuse &= high && caps.float && !self.flat && self.clouds == CloudDetail::Marched;
        // Where temporal anti-aliasing is drawn each frame is one sample a pixel (the history
        // resolves the edges); where it cannot be, multisampling stands in for it, and where the
        // device cannot draw it at all, at the output's size at least: the render scale it was
        // given is what its resolve upscales from, which a spatial upscale draws far blurrier.
        let temporal = self.temporal && high && caps.float && !self.flat;
        if self.temporal && !(high && caps.float) {
            self.render_scale = self.render_scale.max(1.0);
        }
        self.msaa = (self.msaa || self.temporal) && caps.msaa4 && !temporal;
        self.temporal = temporal;
        self.motion_blur = if temporal { self.motion_blur.clamp(0.0, 1.0) } else { 0.0 };
        self.grain = if self.flat { 0.0 } else { self.grain.clamp(0.0, 1.0) };
        self.shadow_resolution = self.shadow_resolution.clamp(256, max_dimension / 2);
        self.image_samples = self.image_samples.clamp(1, 64);
        if !high {
            self.volumetrics = Volumetrics::Off;
        }
        if !(high && caps.float) {
            self.reflections = Reflections::Off;
        }
        self.distortion &= high && caps.float && !self.flat;
        if !high || self.flat {
            self.vfx_volumes = VolumeDetail::Off;
        }
        // WebGL2 cannot read a multisampled depth buffer, which laying them back needs.
        if !high && self.msaa {
            self.vfx_resolution = VfxResolution::Full;
        }
        self.render_scale = self.render_scale.clamp(*RENDER_SCALE.start(), *RENDER_SCALE.end());
        self.sharpen = self.sharpen.clamp(0.0, 1.0);
        self.lamp_distance = self.lamp_distance.clamp(8.0, 2000.0);
        self.hero_shadows = if high { self.hero_shadows.min(HERO_SHADOWS as u32) } else { 0 };
        self.weather = self.weather.clamp(0.0, 1.0);
        self.strands = self.strands.clamp(0.0, 1.0);
        self.fill = if self.fill.is_nan() { DEFAULT_FILL } else { self.fill.max(1.0) };
        self.texture_size = self.texture_size.clamp(MIN_TEXTURE_SIZE, max_dimension);
        self.vfx_texture_size = self.vfx_texture_size.clamp(MIN_TEXTURE_SIZE, max_dimension);
        self
    }

    /// Whether the half-resolution occlusion target is drawn, with the prepass's depth the scene
    /// reads from it: for ambient occlusion, contact shadows, or the light on screen.
    pub(crate) fn screen_occlusion(&self) -> bool {
        self.ambient_occlusion || self.contact_shadows || self.screen_light()
    }

    /// Whether shafts are dragged out of what blooms round the sun (post.rs): with the volumetric
    /// light, whose shafts reach only as far as its volume, and bloom, which spreads them.
    pub(crate) fn sun_shafts(&self) -> bool {
        self.bloom && self.volumetrics != Volumetrics::Off
    }

    /// Whether surfaces read the last frame's picture (`screen_light.rs`): its reflections, its
    /// bounced light.
    pub(crate) fn screen_light(&self) -> bool {
        self.bounce != ScreenDetail::Off || self.surface_reflections != ScreenDetail::Off
    }

    /// The pipelines these settings draw with, for a renderer of `caps` (`image`: an image
    /// renderer).
    pub(crate) fn want(&self, world: bool, image: bool) -> Want {
        Want {
            world,
            whole: true,
            msaa: self.msaa,
            shadow: self.shadows || (world && self.weather > 0.0),
            sun_shadows: self.shadows,
            directional_only: self.lights == 0 && !self.probes,
            // (Whether or not the world is drawn yet, so a preview's pipelines serve the world's.)
            shelter: self.weather > 0.0,
            prepass: self.screen_occlusion() || self.occlusion_culling || (image && !self.flat),
            ao: self.screen_occlusion(),
            screen: self.screen_light(),
            bounce: self.bounce != ScreenDetail::Off,
            soft_shadows: self.soft_shadows,
            motion_blur: self.motion_blur > 0.0,
            bloom: self.bloom,
            shafts: self.sun_shafts(),
            image,
            // Whatever the render scale (which changes at once, Auto's dynamic resolution): it
            // only sizes their targets.
            // (A Flat still is one sample, composited straight into the image.)
            scaled: self.sharpen > 0.0 || (image && !self.flat),
            sharpened: self.sharpen > 0.0,
            strands: self.strands > 0.0,
            weather: world && self.weather > 0.0,
            reflections: self.reflections != Reflections::Off,
            clouds: self.clouds,
            flat: self.flat,
            // The lens's resources at `High`: only while the eye adapts, which only `High` meters.
            lens: self.auto_exposure,
            effects: self.effects,
            skin: self.compute_skinning,
            cloud_reuse: self.cloud_reuse,
            packed: self.packed_vertices,
            distortion: self.distortion,
            volumes: self.vfx_volumes != VolumeDetail::Off,
            half: VfxResolution::wanted(self),
            depth_first: self.depth_first,
            tags: self.tags,
            vfx_compute: self.vfx_compute,
            // Not a setting: wanted while the renderer holds layered meshes (`Renderer::wanted`).
            layered: false,
        }
    }
}

/// The display transform, shared by the composite and the Flat path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "lowercase"))]
pub enum ToneMapping {
    /// Roll off highlights with the grade's contrast and the AgX look.
    AgX,
    /// Keep exposed light linear up to display white, clipping brighter values.
    /// White balance, night adaptation and saturation still apply. Contrast is ignored.
    /// For fixed exposure also turn off [`Settings::auto_exposure`].
    Linear,
}

/// How the sky's clouds are drawn: not at all, as a flat layer (one lookup of their coverage, no
/// shadows cast), or marched through as a volume casting shadows on the ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "camelCase"))]
pub enum CloudDetail {
    Off,
    Flat,
    Marched,
}

/// How finely the light of what is on screen is gathered ([`Settings::bounce`],
/// [`Settings::surface_reflections`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "camelCase"))]
pub enum ScreenDetail {
    Off,
    Low,
    High,
}

/// How finely particles and effects (flame, smoke, patches, bolts) are drawn: at their finest, or
/// leaner for weak devices (coarser noise, fewer ripples: `effects_low.wgsl`), the same shapes.
/// Each is its own variant of the particle and effect modules, so neither carries the other's
/// work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "camelCase"))]
pub enum EffectDetail {
    Low,
    Full,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_are_read_from_a_query_and_every_one_named_is_known() {
        let on = Settings::default();
        let off = SWITCHES.iter().map(|name| format!("{name}=off")).collect::<Vec<_>>().join("&");
        let switched = on.with_switches(&format!("?hud=demo&{off}&grass=0.5"));
        assert!(switched.switches().iter().all(|(_, on)| !on), "{:?}", switched.switches());
        assert!(on.switches().iter().all(|(_, on)| *on), "every technique on by default");
        let back = SWITCHES.iter().map(|name| format!("{name}=1")).collect::<Vec<_>>().join("&");
        assert_eq!(switched.with_switches(&back), on);
        assert_eq!(on.with_switches("shadow_cache=maybe&=off&shadow_cache"), on, "nonsense is ignored");
        assert_eq!(on.switched_as(&switched).switches(), switched.switches());
        assert_eq!(switched.switched_as(&on), on);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn settings_are_read_and_written_by_their_names_and_the_switches_are_never_written() {
        let measured = Settings {
            tone_mapping: ToneMapping::Linear,
            clouds: CloudDetail::Flat,
            vfx_volumes: VolumeDetail::Lean,
            ..Settings::default()
        }
        .with_switches("shadow_cache=off&depth_first=off");
        let json = serde_json::to_value(measured).expect("written");
        assert_eq!(json["toneMapping"], "linear");
        assert_eq!(json["shadowResolution"], 2048);
        assert_eq!((json["clouds"].as_str(), json["vfxVolumes"].as_str()), (Some("flat"), Some("lean")));
        assert_eq!((json["volumetrics"].as_str(), json["vfxResolution"].as_str()), (Some("full"), Some("full")));
        for name in SWITCHES {
            let camel = name.split('_').enumerate().map(|(i, w)| match i {
                0 => w.to_string(),
                _ => w[..1].to_uppercase() + &w[1..],
            });
            assert!(json.get(camel.collect::<String>()).is_none(), "{name} is no setting kept");
        }
        let read: Settings = serde_json::from_value(json).expect("read");
        assert_eq!(read, measured.switched_as(&Settings::default()), "read back, every switch on");
        let some: Settings = serde_json::from_str(r#"{"msaa": false, "reflections": "half"}"#).expect("read");
        assert_eq!(some, Settings { msaa: false, reflections: Reflections::Half, ..Settings::default() });
    }

    /// Temporal anti-aliasing where it cannot be drawn: multisampling instead, and on a device
    /// that cannot draw it at all, not below the output's size (its render scale is the resolve's).
    #[test]
    fn temporal_stands_down_to_multisampling_where_it_cannot_be_drawn() {
        let asked = Settings { temporal: true, msaa: false, render_scale: 0.67, ..Settings::default() };
        let high = Capabilities { tier: Tier::High, hdr: wgpu::TextureFormat::Rgba16Float, float: true, msaa4: true };
        let fallback = Capabilities { tier: Tier::Fallback, ..high };
        let on = asked.clamped(high, 8192);
        assert_eq!((on.temporal, on.msaa, on.render_scale), (true, false, 0.67));
        let flat = Settings { flat: true, ..asked }.clamped(high, 8192);
        assert_eq!((flat.temporal, flat.msaa, flat.render_scale), (false, true, 0.67));
        let webgl = asked.clamped(fallback, 8192);
        assert_eq!((webgl.temporal, webgl.msaa, webgl.render_scale), (false, true, 1.0));
        let larger = Settings { render_scale: 1.25, ..asked }.clamped(fallback, 8192);
        assert_eq!(larger.render_scale, 1.25);
    }
}
