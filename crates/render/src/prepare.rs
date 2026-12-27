//! A fame's preparation: what is drawn and how (`Plan`), the uniforms and instances written for
//! it, culled and sorted.

use integra_math::vec::{dot, normalize_or_zero, sub};

use super::*;
use crate::fill::{EFFECTS_FILL, FillStats, Screen};

/// One frame's decisions, made on the CPU before encoding.
pub(crate) struct Plan {
    /// Main camera uniform, reused while jittering samples of one still image.
    pub(crate) view: ViewUniform,
    /// Draw slots of the models the camera sees.
    pub(crate) main: Vec<u32>,
    /// The tags pass is drawn (`tags`): its pipelines and target are there.
    pub(crate) tags: bool,
    /// Draw slots of the tagged models the camera sees, for the tags pass.
    pub(crate) tagged: Vec<u32>,
    /// Draw slots of the models casting into each cascade.
    pub(crate) cascades: Vec<Vec<u32>>,
    /// Model index per draw slot.
    pub(crate) slot_models: Vec<usize>,
    /// Per draw slot, the share of its strand hair drawn in view and into shadows.
    pub(crate) strand_shares: Vec<[f32; 2]>,
    /// Per draw slot, whether its model's far level is drawn for its surface
    /// (`integra_model::far`).
    pub(crate) far: Vec<bool>,
    /// Per draw slot, how far its model's far level strays from its surface as drawn, metres
    /// (infinite: it has none): a shadow map draws it wherever that is within a texel there.
    pub(crate) far_error: Vec<f32>,
    /// Per cascade, the world size of one of its texels, metres.
    pub(crate) cascade_texels: Vec<f32>,
    /// Whether this encoding needs to populate the shadow atlas.
    pub(crate) shadows: bool,
    /// Whether this encoding skins the frame's models (`skinning`; a still's later samples reuse
    /// the first's).
    pub(crate) skin: bool,
    pub(crate) ambient_occlusion: bool,
    pub(crate) contact_shadows: bool,
    /// The half-resolution normals and depth have a consumer this frame.
    pub(crate) prepass: bool,
    /// Keep the depth attachment for the next particle simulation step.
    pub(crate) collision_depth: bool,
    /// Depth of field (image renderers, a frame with a focus).
    pub(crate) dof: bool,
    /// What the lens does on the GPU this frame (`High`).
    pub(crate) lens: Option<post::LensWork>,
    /// Lights shading the frame, and how they were binned, for the stats.
    pub(crate) lights: u32,
    pub(crate) clusters: ClusterStats,
    /// What the fill budget did to the frame's soft sprites, for the stats.
    pub(crate) fill: FillStats,
    /// Each hero shadow's list of the static meshes' views (lights.rs), its view slot
    /// `HERO_SLOT` on.
    pub(crate) heroes: Vec<usize>,
    /// What the shadow passes draw of each tile (`shadow_cache.rs`).
    pub(crate) shadow_work: shadow_cache::ShadowWork,
    /// Per cascade, the texels of its tile this frame looks up (`shadow::Receivers`).
    pub(crate) receivers: Vec<[u32; 4]>,
    pub(crate) bloom: bool,
    /// The sun is where it throws shafts over the picture (`post::shafts`).
    pub(crate) shafts: bool,
    pub(crate) outlines: bool,
    pub(crate) clear_sky: bool,
    /// The HDR clear replaces a spatially constant sky.
    pub(crate) background: Option<wgpu::Color>,
    pub(crate) clear_surface: bool,
    pub(crate) post_effects: bool,
    /// The shelter map is drawn (`weather`), from this list of the static meshes' views.
    pub(crate) shelter: Option<usize>,
    /// Rain streaks and snowflakes to draw.
    pub(crate) rain: u32,
    pub(crate) snow: u32,
    /// The atmosphere's tables and volume to compute.
    pub(crate) air: air::AirPlan,
    /// The sky's clouds marched at half resolution, partly carried over from the frame before
    /// (clouds.rs); none: the sky marches them itself.
    pub(crate) clouds: Option<clouds::CloudWork>,
    /// Water is in view and drawn over the scene's copy (`water`): the scene pass ends before it.
    pub(crate) water: bool,
    /// Distortions are in view and drawn over a copy of the scene (`distortion`): the last pass
    /// of the scene ends before them.
    pub(crate) distort: bool,
    /// Soft sprites drawn at half resolution (the volumes; the flipbooks with the setting) are in view
    /// (`soft_half`): where among the soft sprites' runs they are laid over the scene
    /// (`soft_order::cut`), the pass ending there.
    pub(crate) half: Option<usize>,
    /// The scene is drawn straight into the output (the Flat path, no screen effect, nothing
    /// scaled), where the output's format is the scene's: no composite.
    pub(crate) direct: bool,
    /// An inset's picture (`inset`): the scene cleared to nothing, no sky, its cover kept as the
    /// picture's alpha.
    pub(crate) transparent: bool,
    /// The scene is the last frame's, still on the targets ([`Renderer::keeps`]): none of it is
    /// drawn, only composited.
    pub(crate) kept: bool,
    /// The scene resolved into the history at the output's size (`temporal`): what the eye, bloom
    /// and the composite read.
    pub(crate) temporal: Option<temporal::TemporalWork>,
    /// The light on screen (screen_light.rs): gathered from the last picture where light bounces,
    /// this frame's kept for the next.
    pub(crate) screen: Option<screen_light::ScreenWork>,
    /// The resolved picture is blurred along its motion (motion_blur.rs), which bloom and the
    /// composite then read.
    pub(crate) blurred: bool,
}

/// Exact dependencies of an unchanged retained scene. Time is included in the uniforms;
/// animated frames always redraw. Mutable caller-owned geometry/effects are excluded.
#[derive(Debug, PartialEq)]
pub(crate) struct SceneKey {
    pub(crate) revisions: [u64; 8],
    pub(crate) meshes: Vec<MeshInstancesId>,
    pub(crate) box_sets: Vec<crate::BoxSetId>,
}

/// `main`, the camera's view of a scene of `size`, as the soft sprites drawn at half resolution
/// see it (`soft_half`): in a viewport of half its size.
pub(crate) fn half_view(main: &ViewUniform, (width, height): (u32, u32)) -> ViewUniform {
    let viewport = [width.div_ceil(2) as f32, height.div_ceil(2) as f32, main.viewport[2], main.viewport[3]];
    ViewUniform { viewport, ..*main }
}

pub(crate) fn halton(mut index: u32, base: u32) -> f32 {
    let mut f = 1.0;
    let mut r = 0.0;
    while index > 0 {
        f /= base as f32;
        r += f * (index % base) as f32;
        index /= base;
    }
    r
}

impl Renderer {
    pub(crate) fn scene_key(&self, frame: &Frame) -> Option<SceneKey> {
        if !frame.boxes.is_empty()
            || !frame.spheres.is_empty()
            || !frame.models.is_empty()
            || !frame.blades.fields.is_empty()
            || !frame.particles.is_empty()
            || !frame.effects.particles.is_empty()
            || !frame.effects.patches.is_empty()
            || frame.effects.burns.is_some()
            || !frame.guides.indices.is_empty()
            || !frame.vfx.is_empty()
        {
            return None;
        }
        let meshes = frame
            .meshes
            .iter()
            .map(|batch| match batch {
                MeshBatch::Retained(id) => Some(*id),
                MeshBatch::Transient { .. } => None,
            })
            .collect::<Option<Vec<_>>>()?;
        Some(SceneKey {
            revisions: [
                self.view_buffer.revision,
                self.scene_buffer.revision,
                self.post_buffer.revision,
                self.meshes.revision,
                self.meshes.shades,
                self.weathering_buffer.revision,
                self.decal_buffer.as_ref().map_or(0, |b| b.revision),
                self.box_sets.revision,
            ],
            meshes,
            box_sets: frame.box_sets.to_vec(),
        })
    }

    /// Whether the scene `frame` draws is the last frame's, unchanged and retained, so its HDR image
    /// is composited again as it is; remembers this one for the next. Not on the Flat path (what
    /// it drew straight to the output is gone), nor under temporal anti-aliasing (`temporal`: its
    /// samples move every frame), nor while there is more to draw of the same scene: `clouds`
    /// carried over from the frames before until every pixel of them was marched for it
    /// (clouds.rs), the light on `screen` until what bounces has settled (screen_light.rs), the
    /// map's ground until all of it in reach is baked (`ground_cache`).
    fn keeps(&mut self, frame: &Frame, clouds: bool, screen: bool, temporal: bool) -> bool {
        let key = self.scene_key(frame);
        let drawn = match (&key, &self.scene_key) {
            (Some(key), Some((last, drawn))) if key == last => *drawn,
            _ => 0,
        };
        let enough = [(clouds, clouds::CYCLE), (screen, screen_light::SETTLES)]
            .into_iter()
            .fold(1, |enough, (on, frames)| if on { enough.max(frames) } else { enough });
        let baked = self.ground_cache.as_ref().is_none_or(ground_cache::GroundCache::settled);
        let kept = drawn >= enough && baked && !self.pipelines.want.flat && !temporal;
        self.scene_key = key.map(|key| (key, if kept { drawn } else { drawn.saturating_add(1) }));
        kept
    }

    /// Everything decided on the CPU: matrices, cascades, lighting, culling; written to the GPU.
    /// The frame's decisions and uploads. `encode_srgb`: the composite's target is not sRGB (the
    /// shader encodes); `final_srgb`: the target the frame ends on is; `still`: a still image
    /// ([`Renderer::render_image`]: the eye adapts at once, jittered samples accumulate).
    pub(crate) fn prepare(
        &mut self,
        frame: &Frame,
        jitter: [f32; 2],
        encode_srgb: bool,
        weight: f32,
        final_srgb: bool,
        still: bool,
    ) -> Plan {
        // Impostors a lost device took, baked again a few a frame (`keep.rs`).
        self.rebake_some();
        self.shelter_for(&frame.weather);
        let camera = &frame.camera;
        self.plan_ground(camera.eye, still);
        let lighting = &frame.lighting;
        let (render_w, render_h) = self.render_size();
        let (w, h) = (render_w as f32, render_h as f32);
        // Under temporal anti-aliasing each frame's sample moves within its pixel (`temporal`); a
        // still takes its own and leaves the history as it was.
        let temporal_on = !still && self.targets.temporal.is_some();
        let jitter = match &self.targets.temporal {
            Some(targets) if temporal_on => targets.jitter((render_w, render_h), (self.width, self.height)),
            _ => jitter,
        };
        let aspect = w / h;
        let CameraAxes { forward, right, up } = camera.axes();
        let view = Mat4::look_at(camera.eye, camera.target, up);
        let projection = Mat4::perspective(camera.fov_y, aspect, camera.near, camera.far);
        let mut jittered = projection;
        jittered.0[2][0] += jitter[0] * 2.0 / w;
        jittered.0[2][1] += jitter[1] * 2.0 / h;
        let view_proj = projection.mul(&view);
        let tan_half = (camera.fov_y * 0.5).tan();
        let outline = (OUTLINE_PX_AT_1080 * h / 1080.0).max(1.0);
        let mut views = [ViewUniform::zeroed(); VIEW_SLOTS as usize];
        views[0] = ViewUniform {
            view_proj: jittered.mul(&view).0,
            inv_view_proj: view_proj.inverse().0,
            view: view.0,
            eye: [camera.eye[0], camera.eye[1], camera.eye[2], 1.0],
            viewport: [w, h, outline, tan_half],
            subject: camera.subject(),
            // y, z: the view depth of a depth `d` is y / (d + z), from the projection itself (so
            // whatever convention the depth keeps). w: the level-of-detail bias textures are sampled
            // at, and the procedural surfaces' footprints scaled by its power of two: under temporal
            // anti-aliasing the output's pixels', not the scene's (`temporal`).
            wind: [
                1.0,
                projection.0[3][2],
                projection.0[2][2],
                if temporal_on { (w / self.width as f32).log2() } else { 0.0 },
            ],
        };

        // Shadows.
        let sun = normalize_or_zero(lighting.sun.direction);
        let shadows = self.settings.shadows && lighting.sun.intensity > 0.0 && sun[1] > -0.05;
        let shadow_distance =
            lighting.shadow_distance.min(self.settings.shadow_distance).min(camera.far).max(camera.near * 4.0);
        let tile = self.settings.shadow_resolution;
        let count = self.settings.cascades.clamp(1, 4) as usize;
        let shape = shadow::CameraShape {
            eye: camera.eye,
            forward,
            right,
            up,
            tan_half_fov: tan_half,
            aspect,
            near: camera.near,
        };
        // Held where they can be (`shadow.rs`, *Holding*), but never for a still, which must not
        // depend on the frames before it.
        let cascades = match (shadows, self.settings.shadow_stagger && !still) {
            (false, _) => Vec::new(),
            (true, true) => shadow::held_cascades(&shape, sun, shadow_distance, count, tile, &mut self.held_cascades),
            (true, false) => shadow::cascades(&shape, sun, shadow_distance, count, tile),
        };
        let basis = shadow::light_basis(sun);
        let mut scene = SceneUniform::zeroed();
        // A cascade whose slice begins past `SWAY_SHADOWS` draws what sways as it stands where the
        // shadow cache keeps what static casters wrote: a cascade with a swaying caster in it is
        // drawn whole every frame of wind (shadow_cache.rs), and that far off a crown's sway is
        // lost in a texel. A still is drawn whole, so it draws every sway.
        let mut rigid = 0u32;
        for (i, c) in cascades.iter().enumerate() {
            let begins = if i == 0 { camera.near } else { cascades[i - 1].split };
            let sways = still || !self.settings.shadow_cache || begins < SWAY_SHADOWS;
            if !sways {
                rigid |= 1 << (1 + i);
            }
            views[1 + i] = ViewUniform {
                view_proj: c.view_proj.0,
                inv_view_proj: IDENTITY,
                view: IDENTITY,
                eye: [0.0; 4],
                viewport: [tile as f32, tile as f32, 0.0, 1.0],
                subject: [0.0; 4],
                wind: [if sways { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
            };
            scene.cascades[i] = c.view_proj.0;
            scene.splits[i] = c.split;
            scene.texel[i] = c.texel;
        }
        self.meshes.rigid = rigid;
        let atlas = (tile * 2) as f32;
        scene.shadow = [1.0 / atlas, count as f32, shadow_distance * 0.85, shadow_distance];

        // Lighting.
        let sun_color = lighting.sun.color.map(|c| c * lighting.sun.intensity);
        scene.sun_dir = [sun[0], sun[1], sun[2], if shadows { 1.0 } else { 0.0 }];
        // The sun's disc: 0.27° radius, drawn a little larger so it reads.
        scene.sun_color = [sun_color[0], sun_color[1], sun_color[2], (0.6f32).to_radians().cos()];
        let mut extra = 0;
        for light in lighting.lights.iter().flatten().take(3) {
            let d = normalize_or_zero(light.direction);
            scene.light_dir[extra] = [d[0], d[1], d[2], 0.0];
            let c = light.color.map(|c| c * light.intensity);
            scene.light_color[extra] = [c[0], c[1], c[2], 0.0];
            extra += 1;
        }
        let sky = &lighting.sky;
        scene.zenith = [sky.zenith[0], sky.zenith[1], sky.zenith[2], extra as f32];
        scene.horizon = [sky.horizon[0], sky.horizon[1], sky.horizon[2], lighting.fog.haze.max(0.0)];
        let fog = &lighting.fog;
        scene.fog = [fog.density.max(0.0), fog.height, fog.falloff.max(0.0), fog.sun_glow.max(0.0)];
        let deck = &fog.deck;
        let drawn = deck.relief > 0.0 && deck.size > 0.0;
        scene.deck = [deck.height, deck.relief.max(0.0), 1.0 / deck.size.max(1.0), if drawn { 1.0 } else { 0.0 }];
        scene.deck_clear = [deck.clear[0], deck.clear[1], deck.clear[2].max(0.0), 0.0];
        let clouds = &sky.clouds;
        // As the settings draw them: none, a flat layer casting no shadow, or marched (once
        // their pipeline is there).
        let detail = if self.pipelines.sky.is_some() { self.settings.clouds } else { CloudDetail::Off };
        scene.clouds = [
            if detail == CloudDetail::Off { 0.0 } else { clouds.coverage.clamp(0.0, 1.0) },
            clouds.altitude,
            1.0 / clouds.size.max(1.0),
            if detail == CloudDetail::Marched { clouds.shadows.clamp(0.0, 1.0) } else { 0.0 },
        ];
        // Cut-outs below this alpha are discarded; with multisampling, alpha to coverage takes
        // the rest (soft leaf edges), so only the faintest are dropped.
        let cut = if self.settings.msaa && self.caps.msaa4 { 0.02 } else { 0.5 };
        scene.wind = [frame.wind[0], frame.wind[1], frame.time, cut];
        scene.carried = if still {
            carried::Carried::still(frame.wind, frame.time)
        } else {
            self.carried.frame(frame.wind, frame.time)
        };
        scene.ground = [sky.ground[0], sky.ground[1], sky.ground[2], sky.haze.max(0.0)];
        scene.look = [lighting.eye_light.max(0.0), 0.0, frame.handover.from, frame.handover.to];
        scene.clearing = frame.clearing.uniform();
        // The volumes' shadows on the scene from the key light, while volumes and shadows are drawn.
        let volumes_drawn = self.pipelines.vfx_volume.is_some()
            && self.targets.volume_depth.is_some()
            && self.settings.vfx_volumes != VolumeDetail::Off;
        if volumes_drawn && shadows {
            let n = volume::casters(frame.vfx.volumes, camera.eye, sun, &mut scene.casters);
            scene.caster_info = [n as f32, 0.0, 0.0, 0.0];
        }
        scene.dim = lighting::night_dim(&lighting.grade);
        // The weather, and what is overhead of it (the shelter map: its view in the last slot).
        let weather = frame.weather.clamped();
        // The shelter map only while rain or snow is drawn (its map and its pipelines are there).
        let sheltered = weather.sheltered() && self.shelter_size > 1 && self.pipelines.box_shadow.is_some();
        let shelter = weather::Shelter::around(camera.eye, self.shelter_size);
        scene.weather = [weather.rain, weather.snow, weather.wetness, weather.cover];
        scene.weather2 =
            [weather.flash, if sheltered { 1.0 } else { 0.0 }, 1.0 / self.shelter_size as f32, weather::SHELTER_REACH];
        scene.shelter = shelter.view_proj.0;
        if sheltered {
            let top = shelter.view_proj.inverse().0;
            views[SHELTER_SLOT] = ViewUniform {
                view_proj: shelter.view_proj.0,
                inv_view_proj: top,
                view: IDENTITY,
                eye: [shelter.center[0], camera.eye[1], shelter.center[1], 1.0],
                viewport: [self.shelter_size as f32, self.shelter_size as f32, 0.0, 1.0],
                subject: [0.0; 4],
                wind: [1.0, 0.0, 0.0, 0.0],
            };
        }
        let panorama = self.air.as_ref().and_then(|tables| tables.panorama.as_ref());
        scene.sh = panorama.map_or_else(|| self.sky_harmonics.get(lighting), |p| p.harmonics);
        // The sky's clouds carried over from the frame before (clouds.rs) while they are marched
        // and their pipelines are there; never for a still, which marches every pixel and leaves
        // the history as it was.
        let reuse_clouds =
            self.pipelines.cloud_march.is_some() && self.pipelines.sky_reused.is_some() && scene.clouds[0] > 0.0;
        // Steady cloud lighting (sun + sky ambient, without transient flashes) for temporal gain.
        let cloud_light = [0, 1, 2].map(|k| sun_color[k] + scene.sh[0][k].max(0.0));
        let clouds = match &mut self.targets.clouds {
            Some(_) if still => None,
            Some(targets) if reuse_clouds => Some(targets.plan(
                &self.queue,
                clouds::Seen {
                    view_proj,
                    eye: camera.eye,
                    forward,
                    clouds: scene.clouds,
                    sun,
                    light: cloud_light,
                },
            )),
            Some(targets) => {
                targets.forget();
                None
            }
            None => None,
        };
        // The atmosphere: its tables on `High`, the volume as far as the shadows reach.
        let volume = panorama.is_none() && shadows && self.targets.air.as_ref().is_some_and(air::FrameAir::has_volume);
        let drawn = panorama.is_none() && self.air.is_some() && lighting.sky.air.is_some();
        let reach = if volume { shadow_distance.min(air::VOLUME_REACH) } else { 0.0 };
        scene.air = air::uniform(lighting, camera.eye[1], drawn, reach, camera.far);
        if panorama.is_some() {
            scene.air[0][0] = -1.0; // sky_view_map holds a panorama instead of the atmosphere's sky view.
        }
        // (An inset has the world's tables and none of its environment: `inset_settings`.)
        let mapped = self.settings.environment;
        let (air_plan, levels) = match &mut self.air {
            Some(tables) => (
                tables.plan(lighting, camera.eye, volume, still, mapped),
                if mapped { tables.environment_levels() } else { 0 },
            ),
            None => (air::AirPlan::default(), 0),
        };
        // What turns the dithers of the shadows and of the light on screen, which temporal
        // anti-aliasing averages: 1 to 8, 0 without it.
        let turn = match &self.targets.temporal {
            Some(targets) if temporal_on => targets.turn(),
            _ => 0,
        };
        scene.detail =
            [SUN_TANGENT, levels as f32, if self.settings.surface_detail { 1.0 } else { 0.0 }, turn as f32];
        // The prepass, for whatever reads it, once its targets and pipelines are there.
        let depth_ready = self.targets.prepass.is_some() && self.pipelines.box_pre.is_some();
        // Ambient occlusion and contact shadows once their targets and pipelines are there: gathered
        // with the light on screen where that bounces.
        let gathers = self.targets.screen.as_ref().is_some_and(screen_light::ScreenTargets::gathers);
        let ao_ready = depth_ready && (gathers || (self.targets.ao.is_some() && self.pipelines.ssao.is_some()));
        let ambient_occlusion = ao_ready && self.settings.ambient_occlusion && lighting.ambient_occlusion > 0.0;
        // Contact shadows where the sun casts them (and the scene has float targets for them).
        let contact_shadows = ao_ready && self.settings.contact_shadows && shadows && self.caps.float;
        scene.look[1] = if contact_shadows { 1.0 } else { 0.0 };
        scene.ground_water = [lighting.puddles.clamp(0.0, 1.0), 0.0, 0.0, 0.0];
        let contact =
            if contact_shadows { [dot(sun, right), dot(sun, up), -dot(sun, forward), CONTACT_LENGTH] } else { [0.0; 4] };
        let contact_fade =
            [CONTACT_FADE[0], CONTACT_FADE[1], CONTACT_THICKNESS, if ambient_occlusion { 1.0 } else { 0.0 }];
        let seen = temporal::Seen {
            view_proj,
            eye: camera.eye,
            forward,
            flash: weather.flash,
            sky: temporal::least_sky(&scene.sh),
            settings: self.settings,
        };
        // The light on screen: what bounces and what surfaces mirror, from the last picture.
        let radius = lighting.occlusion_radius.max(0.01);
        let on_screen = match &mut self.targets.screen {
            Some(targets) if depth_ready => Some(targets.plan(
                &self.queue,
                seen,
                screen_light::Gathering {
                    lens: [projection.0[0][0], projection.0[1][1]],
                    view,
                    occlusion: ambient_occlusion.then_some(radius),
                    contact,
                    contact_fade,
                    bounce: self.settings.bounce,
                    turn: turn as f32 / 8.0,
                },
                still,
            )),
            _ => None,
        };
        if let Some(work) = &on_screen {
            (scene.previous, scene.screen) = work.uniform(&self.settings);
        }
        scene.params = [
            if ambient_occlusion { 1.0 } else { 0.0 },
            lighting.ambient_occlusion.clamp(0.0, 1.0),
            lighting.rim.max(0.0),
            if sky.sun_disc { 1.0 } else { 0.0 },
        ];
        // The local lights (lights.rs): those whose light reaches into the camera's view.
        self.profiler.mark("prepare lights");
        let light_frustum = Frustum::new(frustum_planes(&view_proj.0));
        let light_camera = lights::ClusterCamera::new(camera, aspect, self.settings.lamp_distance);
        let held = self.local.prepare(
            &self.queue,
            &lights::LightFrame {
                points: frame.effects.lights,
                lamps: frame.effects.lamps,
                camera: light_camera,
                time: frame.time,
                still,
                reach: self.settings.lamp_distance,
                heroes: if self.settings.shadows { self.settings.hero_shadows as usize } else { 0 },
                most: self.settings.lights as usize,
            },
            |c, r| light_frustum.intersects_sphere(c, r),
            &mut scene.points,
        );
        scene.point_info = [held as f32, lighting.lamps.clamp(0.0, 1.0), 0.0, 0.0];
        self.balance.hold(&mut scene, &mut self.local);
        for (i, hero) in self.local.heroes.iter().enumerate() {
            let tile = lights::HERO_TILE as f32 * hero.scale;
            views[HERO_SLOT + i] = ViewUniform {
                view_proj: hero.view_proj.0,
                inv_view_proj: IDENTITY,
                view: IDENTITY,
                eye: [hero.at[0], hero.at[1], hero.at[2], 1.0],
                viewport: [tile, tile, 0.0, 1.0],
                subject: [0.0; 4],
                wind: [1.0, 0.0, 0.0, 0.0],
            };
        }
        if let Some(veil) = frame.effects.veil.filter(|v| v.density > 0.0 && v.density.is_finite()) {
            let c = veil.color.map(|c| c.max(0.0));
            scene.veil = [c[0], c[1], c[2], veil.density];
        }
        if let Some(burns) = frame.effects.burns.filter(|b| b.cell > 0.0 && b.size > 0) {
            let size = burns.size.min(BURNS_SIZE);
            let row = (burns.size * 2) as usize;
            if burns.texels.len() >= row * size as usize {
                uploads::write_texture(
                    &self.queue,
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.burns.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    burns.texels,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(burns.size * 2),
                        rows_per_image: Some(size),
                    },
                    wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
                );
                scene.burns = [burns.origin[0], burns.origin[1], 1.0 / burns.cell, size as f32];
            }
        }

        // Post.
        self.profiler.mark("prepare post");
        let grade = &lighting.grade;
        let bloom = self.settings.bloom && grade.bloom > 0.0;
        let balance = lighting::white_balance(grade.temperature, grade.tint);
        // (Resolved temporally, the picture is at the output's size already.)
        let scaled = !temporal_on && self.targets.scaled.as_ref().is_some_and(|s| s.low.is_some());
        let sharpened = temporal_on && self.sharpens();
        let accumulating = still && self.targets.accumulation.is_some();
        // Under a render scale the composite goes into the display-encoded picture upscaled, as it
        // does to be sharpened; jittered samples of a still accumulate linear light, and their copy
        // goes there.
        let composite_encodes = if (scaled && !accumulating) || sharpened { true } else { encode_srgb };
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let focus = frame.lens.focus.filter(|f| f.aperture > 0.0 && f.distance > 0.0 && f.distance.is_finite());
        let dof = focus.is_some() && self.targets.dof.is_some() && self.caps.float;
        let collision_depth = depth_ready
            && self.settings.vfx_compute
            && self.pipelines.vfx_compute.is_some()
            && frame.vfx.sim.layers.iter().any(|layer| layer.depth != 0);
        let needs_depth =
            depth_ready && (ambient_occlusion || contact_shadows || on_screen.is_some() || dof || collision_depth);
        let exposure = 2f32.powf(grade.exposure);
        let flat = self.pipelines.want.flat;
        scene.display = [exposure, grade.contrast.max(0.1), grade.saturation.max(0.0), 0.0];
        scene.balance = [balance[0], balance[1], balance[2], flag(self.settings.tone_mapping == ToneMapping::Linear)];
        let lens = self.lens.as_mut().filter(|_| !flat).map(|lens| {
            lens.prepare(
                &self.queue,
                &post::Metering {
                    auto: self.settings.auto_exposure && frame.lens.exposure.auto,
                    exposure: frame.lens.exposure,
                    grade: exposure,
                    saturation: grade.saturation.max(0.0),
                    flash: weather.flash,
                    time: (!still).then_some(frame.time),
                },
            )
        });
        let (edge, edge_tint) = frame.edge.uniform();
        // What the shafts add is laid over a level of bloom: over its share of the picture.
        let levels = self.targets.bloom_down.len() as f32;
        let mut shafts = match &self.targets.shafts {
            Some(_) if bloom && sky.sun_disc => post::shafts(&view_proj, camera.eye, lighting, aspect),
            _ => [0.0; 4],
        };
        shafts[2] *= levels / grade.bloom.clamp(1e-3, 1.0);
        // (Metered by the lens as the eye adapts: with the rest of it, or not at all.)
        let local = self.settings.local_exposure
            && lens.is_some_and(|work| work.meter)
            && self.settings.tone_mapping == ToneMapping::AgX;
        let mut post = PostUniform {
            local: if local { post::LOCAL_EXPOSURE } else { [0.0; 4] },
            lens: [
                post::BLOOM_THRESHOLD,
                post::BLOOM_KNEE,
                focus.map_or(0.0, |f| f.distance),
                if dof { focus.map_or(0.0, |f| f.aperture) } else { 0.0 },
            ],
            output: [flag(scaled), flag(final_srgb), self.settings.sharpen, flag(self.transparent)],
            a: [exposure, if bloom { grade.bloom.clamp(0.0, 1.0) } else { 0.0 }, flag(composite_encodes), weight],
            grade: [
                grade.contrast.max(0.1),
                grade.saturation.max(0.0),
                grade.vignette.max(0.0),
                levels,
            ],
            balance: scene.balance,
            ao: [projection.0[0][0], projection.0[1][1], radius, 0.0],
            speed: [
                frame.speed.amount.clamp(0.0, 1.0),
                frame.speed.focus[0],
                frame.speed.focus[1],
                frame.speed.lines.clamp(0.0, 1.0),
            ],
            rush: [frame.speed.flash.clamp(0.0, 1.0), frame.time, frame.speed.keep[0], frame.speed.keep[1]],
            tint: [frame.speed.tint[0], frame.speed.tint[1], frame.speed.tint[2], self.settings.grain],
            engulf: [
                frame.engulf.tint[0].max(0.0),
                frame.engulf.tint[1].max(0.0),
                frame.engulf.tint[2].max(0.0),
                frame.engulf.amount.clamp(0.0, 1.0),
            ],
            engulf2: [frame.engulf.release.clamp(0.0, 1.0), frame.engulf.ripple.clamp(0.0, 1.0), 0.0, 0.0],
            slow: [
                frame.slow.amount.clamp(0.0, 1.0),
                frame.slow.ripple.clamp(0.0, 1.0),
                frame.slow.ripple_strength.clamp(0.0, 1.0),
                0.0,
            ],
            slow_tint: [frame.slow.tint[0].max(0.0), frame.slow.tint[1].max(0.0), frame.slow.tint[2].max(0.0), 0.0],
            impacts: [[0.0; 4]; 4],
            impact_chroma: [0.0; 4],
            edge,
            edge_tint,
            contact,
            dim: lighting::night_dim(grade),
            shafts,
            contact_fade,
        };
        for (i, impact) in frame.impacts.iter().enumerate() {
            let (place, look, chroma) = impact.uniform();
            post.impacts[i * 2] = place;
            post.impacts[i * 2 + 1] = look;
            post.impact_chroma[i] = chroma;
        }

        // The soft sprites drawn at half resolution see as the camera does, in a viewport of half
        // the scene's size (`soft_half`).
        if self.targets.half.is_some() {
            views[HALF_SLOT] = half_view(&views[0], (render_w, render_h));
        }
        let mut view_bytes = [0u8; (VIEW_STRIDE * VIEW_SLOTS) as usize];
        for (i, v) in views.iter().enumerate() {
            let start = i * VIEW_STRIDE as usize;
            view_bytes[start..start + size_of::<ViewUniform>()].copy_from_slice(bytemuck::bytes_of(v));
        }
        self.view_buffer.write(&self.queue, 0, &view_bytes);
        self.scene_buffer.write(&self.queue, 0, bytemuck::bytes_of(&scene));
        self.post_buffer.write(&self.queue, 0, bytemuck::bytes_of(&post));
        if self.weatherings.dirty {
            self.weathering_buffer.write(&self.queue, 0, self.weatherings.bytes());
            self.weatherings.dirty = false;
        }
        self.profiler.mark("prepare probes");
        self.indirect.prepare(&self.queue, lighting, &scene.sh, camera.eye, self.settings.probes);
        // (Decals are `High`'s: `Fallback` has no buffer for them.)
        if let Some(buffer) = &mut self.decal_buffer {
            self.decals.prepare_into(&self.queue, buffer, camera.eye, frame.vfx.decals);
        }
        self.guides.upload(&self.device, &self.queue, &frame.guides);
        // The tags pass (`tags`) while its pipelines and target are there: the guides' tags, and
        // below the models'.
        let tagging = self.pipelines.tags.is_some() && self.targets.tags.is_some();
        self.guides.upload_tags(&self.device, &self.queue, &frame.guides, tagging.then_some(frame.tags.guides));
        // Every view the frame culls for, in the order its passes draw them: the camera's
        // frustum, each cascade's caster prism (so far scenery is not drawn into near shadow
        // maps), what is overhead around the camera (the shelter map's casters), each hero
        // shadow's lamp (within its reach and its view). Boxes, spheres and static meshes are
        // tested against all of them at once (visibility.rs).
        let planes = frustum_planes(&view_proj.0);
        let frustum = Frustum::new(planes);
        // What of the sun's cascades this frame looks up (`shadow::Receivers`).
        let receivers = std::cell::RefCell::new(shadow::Receivers::new(&shape, &basis, &cascades, tile));
        let in_frustum = |c: [f32; 3], r: f32| {
            let seen = frustum.intersects_sphere(c, r);
            if seen && !frustum.intersects_sphere(c, -r) {
                // A soft sprite is lit at its centre, or halfway to it from its corners.
                receivers.borrow_mut().light(c, r);
            }
            seen
        };
        // The fog effects bring, into the volume (air.rs) while it is drawn.
        if let (true, Some(tables)) = (air_plan.volume, &mut self.air) {
            tables.upload_fog(&self.queue, frame.vfx.fog, camera.eye, reach, in_frustum);
        }
        self.profiler.mark("prepare effects");
        self.blades.prepare(&self.queue, &frame.blades, camera.eye, &view_proj);
        // The soft sprites, held to the frame's fill (`fill.rs`): the particles first, the effects'
        // with what they left (at least a share of it).
        let most_particles = self.settings.particles as usize;
        let screen = Screen { eye: camera.eye, forward, right, up, tan_half, aspect };
        let budget = self.settings.fill;
        let fill = self.particles.upload(
            &self.device,
            &self.queue,
            frame.particles,
            &screen,
            in_frustum,
            most_particles,
            budget,
        );
        let left = (budget - fill.drawn).max(budget * EFFECTS_FILL);
        let fill = fill.and(self.effects.upload(&self.device, &self.queue, &frame.effects, &screen, in_frustum, left));
        let left = (budget - fill.drawn).max(budget * EFFECTS_FILL);
        // Distortions while their pipelines and target are there (`distortion`).
        let distortions = self.pipelines.vfx_distort.is_some() && self.targets.distortion.is_some();
        let fill = fill.and(self.vfx.prepare(
            &self.device,
            &self.queue,
            &frame.vfx,
            &screen,
            in_frustum,
            left,
            distortions,
            // On the GPU while its pipelines are there (`High`, built with the world's rest).
            self.pipelines.vfx_compute.as_ref().filter(|_| self.settings.vfx_compute),
            // The half-resolution prepass's depth (the previous frame's when the simulation steps, at
            // the frame's start), what simulated particles meet (`vfx_sim`).
            self.targets.prepass.as_ref().filter(|_| collision_depth)
                .map(|(_, depth)| (depth, [render_w.div_ceil(2).max(1), render_h.div_ceil(2).max(1)])),
            view_proj.0,
        ));
        // The volumes marched per pixel (`volume`), while their pipeline and their depth are there.
        let marched = self.pipelines.vfx_volume.is_some() && self.targets.volume_depth.is_some();
        self.volumes.prepare(
            &self.device,
            &self.queue,
            self.layouts.volumes.as_deref(),
            frame.vfx.volumes,
            &screen,
            in_frustum,
            if marched { self.settings.vfx_volumes } else { VolumeDetail::Off },
            // Marched into the half-resolution target.
            (render_w / 2).max(1) as f32 * (render_h / 2).max(1) as f32,
        );
        let (eye, forward) = (screen.eye, screen.forward);
        self.trails.prepare(&self.device, &self.queue, &frame.vfx.trails, eye, forward, in_frustum, distortions);
        // Every kind in one back-to-front order (`soft_order.rs`), by its index there.
        self.soft_order.order(
            &[
                self.particles.depths(),
                self.effects.depths(),
                self.vfx.sprite_depths(),
                self.vfx.ribbon_depths(),
                self.vfx.mesh_depths(),
                self.vfx.emitted_depths(),
                self.volumes.depths(),
                self.vfx.simulated_depths().0,
                self.vfx.simulated_depths().1,
                self.trails.depths(),
            ],
            soft_order::MOST_RUNS,
        );

        // The volumes, and with the setting the flipbooks (the frame's own, the emitters' and those
        // simulated on the GPU), at half resolution (`soft_half`) while their pipelines and targets
        // are there, laid over the scene where the fewest sprites are drawn the wrong way round.
        let resolution = self.settings.vfx_resolution;
        let heavy = !self.volumes.depths().is_empty()
            || (resolution == VfxResolution::Half
                && !(self.vfx.sprite_depths().is_empty()
                    && self.vfx.emitted_depths().is_empty()
                    && self.vfx.simulated_depths().1.is_empty()));
        let half = (self.pipelines.soft_half.is_some() && self.targets.half.is_some() && heavy)
            .then(|| soft_order::cut(&self.soft_order.runs, |kind| resolution.halves(kind)));

        let mut receivers = receivers.into_inner();
        // Drawn whole: for a still, whose jittered samples share one atlas; and wherever something is
        // looked up that is not known here (an impostor off the picture, a particle simulated on the
        // GPU).
        let corner = tan_half * (1.0 + aspect * aspect).sqrt();
        receivers.everywhere_from(self.meshes.nearest_impostor(frame.meshes) / (1.0 + corner * corner).sqrt());
        let (particles, sprites) = self.vfx.simulated_depths();
        let whole = still || !(particles.is_empty() && sprites.is_empty());
        #[cfg(test)]
        let whole = whole || self.whole_cascades;
        // One that stayed where it was may be kept for the frames to come (shadow_cache.rs).
        for (i, c) in cascades.iter().enumerate() {
            if whole || self.last_cascades.get(i) == Some(&c.view_proj) {
                receivers.everywhere(i);
            }
        }
        self.last_cascades.clear();
        self.last_cascades.extend(cascades.iter().map(|c| c.view_proj));
        self.profiler.mark("prepare boxes");
        let mut mesh_views = vec![MeshView::new(planes)];
        mesh_views.extend((0..cascades.len()).map(|c| MeshView::new(receivers.planes(c))));
        let shelter_list = sheltered.then_some(mesh_views.len());
        if sheltered {
            mesh_views.push(MeshView::new(shelter.planes()));
        }
        let hero_lists: Vec<usize> = (0..self.local.heroes.len()).map(|i| mesh_views.len() + i).collect();
        mesh_views.extend(self.local.heroes.iter().map(|h| MeshView::local(h.planes(), h.at, h.reach)));
        let leaving = visibility::Leaving { eye: camera.eye, clearing: scene.clearing, handover: frame.handover };
        self.meshes.leaving = leaving;
        // Panes of glass go to the glass pass alone, which only the camera draws.
        self.glass_boxes.clear();
        if frame.boxes.iter().any(Instance::glass) {
            self.opaque_boxes.clear();
            for b in frame.boxes {
                if b.glass() { &mut self.glass_boxes } else { &mut self.opaque_boxes }.push(*b);
            }
            self.box_instances.prepare(&self.device, &self.queue, &self.opaque_boxes, &mesh_views, &leaving);
        } else {
            self.box_instances.prepare(&self.device, &self.queue, frame.boxes, &mesh_views, &leaving);
        }
        self.glass_instances.prepare(&self.device, &self.queue, &self.glass_boxes, &mesh_views[..1], &leaving);
        self.box_sets.prepare(frame.box_sets, &mesh_views, &leaving);
        self.sphere_instances.prepare(&self.device, &self.queue, frame.spheres, &mesh_views, &leaving);
        let cull_camera = cull::CullCamera {
            view: view.0,
            scale: [projection.0[0][0], projection.0[1][1]],
            occlusion: depth_ready && self.settings.occlusion_culling,
            temporal: !still,
            eye: frame.camera.eye,
            depth_eye: self.meshes.lod_anchor(frame.camera.eye),
        };
        if let (true, Some((pre_color, _))) = (cull_camera.occlusion, &self.targets.prepass) {
            let size = (pre_color.texture.width(), pre_color.texture.height());
            self.meshes.bind_prepass(&self.device, &pre_color.view, size);
        }
        // What sways in this wind moves in the shadow maps (`shadow_cache.rs`; `wind_offset`'s
        // threshold).
        self.meshes.windy = frame.wind[0].hypot(frame.wind[1]) >= 1e-3;
        self.profiler.mark("prepare meshes");
        let prepass =
            self.meshes.prepare(&self.device, &self.queue, frame.meshes, &mesh_views, needs_depth, cull_camera);
        // Shattered objects (`shatter`), culled for the same views by where their pieces can be.
        self.shatters.prepare(&self.device, &self.queue, frame.vfx.shattered, &mesh_views);
        // fs_sky_clear is constant only for a featureless gradient. Flat applies its
        // grade in the sky shader, and an inset needs the clear alpha left untouched.
        let background = (!flat
            && !self.transparent
            && scene.air[0][0] == 0.0
            && sky.air.is_none()
            && !sky.sun_disc
            && sky.haze == 0.0
            && sky.zenith == sky.horizon
            && sky.horizon == sky.ground
            && scene.clouds[0] == 0.0
            && !sky.clouds.storm.drawn()
            && scene.weather2[0] == 0.0
            && scene.deck[3] == 0.0
            && scene.veil[3] == 0.0
            && sky.zenith.iter().all(|c| c.is_finite() && *c >= 0.0))
        .then(|| {
            // common.wgsl encode_hdr, before multisampling and tone mapping.
            let [r, g, b] = sky.zenith;
            let scale = 1.0 + r.max(g).max(b);
            wgpu::Color { r: (r / scale).into(), g: (g / scale).into(), b: (b / scale).into(), a: 1.0 }
        });
        self.profiler.mark("prepare main bundle");
        self.meshes.prepare_main_bundle(
            &self.device,
            &self.pipelines.mesh_passes(Pass::Opaque { clear: scene.clear_surface() }),
            self.settings.depth_first.then(|| self.pipelines.mesh_passes(Pass::DepthFirst)).as_ref(),
            &self.targets.view_b,
            self.scene_format(),
            if self.settings.msaa { 4 } else { 1 },
            (frame.boxes.is_empty()
                && frame.box_sets.is_empty()
                && frame.spheres.is_empty()
                && frame.models.is_empty()
                && frame.vfx.shattered.is_empty()
                && frame.blades.fields.is_empty())
            // (Not the sky drawn over the reused clouds: its group 1 changes every frame; nor in
            // an inset, which draws none.)
            .then_some(self.pipelines.sky_for(scene.clouds[0] <= 0.0))
            .filter(|_| clouds.is_none() && !self.transparent && background.is_none()),
        );
        self.profiler.mark("prepare models");
        // Cull first: models visible to neither the camera nor a shadow cascade need no bone,
        // material or cloth upload. Camera and shadow visibility remain independent.
        let mut instances = Vec::new();
        let mut main = Vec::new();
        // While the tags pass is drawn: each slot's tag, and the tagged slots the camera sees.
        let (mut tags, mut tagged) = (Vec::new(), Vec::new());
        let mut casting = vec![Vec::new(); cascades.len()];
        // Under temporal anti-aliasing, per slot: which model it is a frame later (the model and
        // its order among the frame's instances of it) and whether its motion is drawn (seen,
        // solid): `temporal::Moved`.
        let mut motion = Vec::new();
        let mut order: std::collections::HashMap<usize, u32> = std::collections::HashMap::new();
        // Per cascade, the texels its models reach (what moves in it, `shadow_cache.rs`).
        let mut moving: Vec<Option<[u32; 4]>> = vec![None; cascades.len()];
        // The pixels a picture is resolved to: the render's, finer by the bias its surface maps
        // are sampled with (view.wind.w: a temporal upscale resolves the output's).
        let resolved = h * (-views[0].wind[3]).exp2();
        let mut rebind = false;
        for (index, instance) in frame.models.iter().enumerate() {
            let Some(Some(model)) = self.models.get_mut(instance.model.0) else { continue };
            let nth = if temporal_on {
                let count = order.entry(instance.model.0).or_insert(0);
                *count += 1;
                *count - 1
            } else {
                0
            };
            let (center, radius) = transform_sphere(&instance.transform, model.center, model.radius);
            let seen = frustum.intersects_sphere(center, radius);
            // How large a metre of it is on screen, for whoever decides which of its maps' levels
            // the GPU holds (`Renderer::model_maps`): one out of view at half that, so it is
            // ready when the camera turns but gives way to what is in view.
            if let Some(surface) = &mut model.surface {
                let to = sub(center, camera.eye);
                let distance = dot(to, to).sqrt().max(camera.near);
                let pixels = resolved / (2.0 * tan_half * distance) * radius / model.radius;
                rebind |= surface.drawn(frame.time, if seen { pixels } else { pixels * 0.5 });
            }
            let mut mask = 0u8;
            for c in 0..cascades.len() {
                mask |= (mesh_views[1 + c].sees_carrying(center, radius, 0.0) as u8) << c;
            }
            if !seen && mask == 0 {
                continue;
            }
            let slot = instances.len() as u32;
            instances.push(instance);
            if temporal_on {
                motion.push(((instance.model.0, nth), seen && instance.dissolve <= 0.0));
            }
            if seen {
                main.push(slot);
            }
            if tagging {
                let tag = frame.tags.models.get(index).copied().unwrap_or(0);
                tags.push(tag);
                if seen && tag != 0 {
                    tagged.push(slot);
                }
            }
            for (c, list) in casting.iter_mut().enumerate() {
                if mask & (1 << c) != 0 {
                    list.push(slot);
                    let reach = cascades[c].texels(center, radius, tile, shadow_cache::MOVING_MARGIN);
                    moving[c] = shadow_cache::union(moving[c], reach);
                }
            }
        }
        if rebind {
            self.rebind_surfaces();
        }
        // A cascade's models one model after another: their draws share the model's buffers and
        // textures (bound.rs), and a depth-only picture is the same in any order.
        for list in &mut casting {
            list.sort_by_key(|&slot| instances[slot as usize].model.0);
        }
        // What of each cascade the shattered objects drawn into it reach.
        for (c, cascade) in cascades.iter().enumerate() {
            for (center, radius) in self.shatters.spheres_in(1 + c) {
                moving[c] = shadow_cache::union(moving[c], cascade.texels(center, radius, tile, shadow_cache::MOVING_MARGIN));
            }
        }
        self.profiler.mark("prepare shadow plan");
        // (Of a scene kept no shadow map is drawn: what each tile holds stays as it was.)
        let kept = self.keeps(frame, clouds.is_some(), on_screen.is_some(), temporal_on);
        let shadow_work = match kept {
            true => shadow_cache::ShadowWork::default(),
            false => self.plan_shadows(&cascades, &moving, &hero_lists, still),
        };
        let receivers = (0..cascades.len()).map(|c| receivers.rect(c)).collect();
        self.profiler.mark("prepare draws");
        let (far, far_error) = self.upload_draws(&instances, &tags, &motion, camera.eye, tan_half, h);
        // The history's work, once the models whose motion is drawn are known.
        let velocities = self.temporal.as_ref().is_some_and(|_| self.moved.upload(&self.device, &self.queue).is_some());
        let temporal = match &mut self.targets.temporal {
            Some(targets) if temporal_on => Some(targets.plan(
                &self.queue,
                seen,
                temporal::FrameView {
                    render: (render_w, render_h),
                    output: (self.width, self.height),
                    jitter,
                    jittered: jittered.mul(&view),
                    depth: [projection.0[3][2], projection.0[2][2]],
                },
                velocities,
            )),
            _ => None,
        };
        let blurred = match (&mut self.targets.blur, &temporal) {
            (Some((blur, _)), Some(work)) => blur.plan(&self.queue, self.settings.motion_blur, frame.time, work.moving),
            _ => false,
        };
        let water = match (&self.water, &self.targets.water, &self.pipelines.water_screen) {
            (Some(passes), Some(target), Some(_))
                if self
                    .meshes
                    .counts(&self.pipelines.mesh_passes(Pass::Blended), 0, static_mesh::Layer::All)
                    .next()
                    .is_some() =>
            {
                passes.write(&self.queue, target, &lighting.water, self.settings.reflections);
                true
            }
            _ => false,
        };
        Plan {
            clouds,
            water,
            distort: distortions && (self.vfx.distorts() || self.trails.distorts()),
            half,
            view: views[0],
            main,
            tags: tagging,
            tagged,
            cascades: casting,
            slot_models: instances.iter().map(|m| m.model.0).collect(),
            strand_shares: self.strand_shares.clone(),
            far,
            far_error,
            cascade_texels: cascades.iter().map(|c| c.texel).collect(),
            shadows,
            skin: true,
            ambient_occlusion,
            contact_shadows,
            prepass,
            collision_depth,
            dof,
            lens,
            lights: self.local.shaded.len() as u32,
            clusters: self.local.stats,
            fill,
            heroes: hero_lists,
            shadow_work,
            receivers,
            bloom,
            shafts: shafts[2] > 0.0,
            outlines: frame.outlines,
            clear_sky: scene.clouds[0] <= 0.0,
            background,
            clear_surface: scene.clear_surface(),
            post_effects: post.has_effects(),
            // Straight to the output: the Flat path with nothing for the composite to do (an
            // inset's cover is the composite's to keep).
            direct: flat
                && !self.transparent
                && !post.has_effects()
                && !scaled
                && !accumulating
                && self.render_size() == (self.width, self.height),
            transparent: self.transparent,
            kept,
            temporal,
            screen: on_screen,
            blurred,
            shelter: shelter_list,
            rain: self.weather_count(weather.counts().0),
            snow: self.weather_count(weather.counts().1),
            air: air_plan,
        }
    }

    /// Whether a picture resolved temporally is sharpened on its way out, its targets and pipelines
    /// there for it.
    pub(crate) fn sharpens(&self) -> bool {
        self.targets.scaled.is_some() && self.pipelines.upscale.is_some()
    }

    /// The share of `count` rain streaks or snowflakes the settings draw, none without the
    /// weather's pipelines.
    pub(crate) fn weather_count(&self, count: u32) -> u32 {
        if self.pipelines.rain_main.is_none() { 0 } else { (count as f32 * self.settings.weather).round() as u32 }
    }

    /// The draw uniforms of `models`, one slot each, `tags` their tags (one per slot, or none),
    /// `motion` which model each is a frame later and whether its motion is drawn (one per slot
    /// under temporal anti-aliasing, else none: `temporal::Moved`): per slot, whether its model's
    /// far level stands in for its surface, seen from `eye` through a camera with `tan_half_fov`
    /// and `height` pixels (`integra_model::far::stands_in`), and how far that level strays as
    /// drawn (metres; infinite where there is none).
    pub(crate) fn upload_draws(
        &mut self,
        models: &[&ModelInstance],
        tags: &[u32],
        motion: &[((usize, u32), bool)],
        eye: [f32; 3],
        tan_half_fov: f32,
        height: f32,
    ) -> (Vec<bool>, Vec<f32>) {
        self.cloth.live.clear();
        self.strand_shares.clear();
        if models.len() as u64 > self.draws.capacity {
            let capacity = (models.len() as u64).next_power_of_two();
            self.draws = DrawBuffer::new(&self.device, &self.layouts.draw, capacity);
        }
        // Last frame's skinning is not run again (its models may be released since).
        if let Some(skin) = &mut self.skin {
            skin.begin();
        }
        // The frame before's skinned models, for this frame's motion: only while motion is wanted
        // and every model was skinned in the compute pass.
        let skinning = self.pipelines.want.skin && self.skin.is_some();
        if models.is_empty() || motion.is_empty() || !skinning {
            self.moved.forget();
        } else {
            self.moved.begin();
        }
        if models.is_empty() {
            self.draw_bytes.clear();
            return (Vec::new(), Vec::new());
        }
        let mut far = Vec::with_capacity(models.len());
        let mut far_error = Vec::with_capacity(models.len());
        self.draw_bytes.resize(models.len() * DRAW_STRIDE as usize, 0);
        // Compute skinning (skinning.rs) while its pipelines are the ones drawn with: each
        // instance's run of the skinned vertices.
        for (slot, instance) in models.iter().enumerate() {
            let model = self.models[instance.model.0].as_ref().expect(UPLOADED);
            let vertices = (model.vertices.size() / size_of::<ModelVertex>() as u64) as u32;
            let mut place = skinning::Place::default();
            if let (true, Some(skin)) = (skinning, &mut self.skin) {
                skin.model(&self.device, instance.model.0, &model.vertices);
                place = skin.place(instance.model.0, vertices);
            }
            // Simulated cloth: this slot's posed vertices, if they fit the model.
            let posed = match &model.cloth {
                Some(c) if instance.cloth.len() == c.vertex_count as usize => Some(&instance.cloth),
                _ => None,
            };
            if let Some(vertices) = posed {
                let size = std::mem::size_of_val(vertices.as_slice()) as u64;
                if self.cloth.buffers.len() <= slot {
                    self.cloth.buffers.resize_with(slot + 1, || {
                        (
                            self.device.create_buffer(&wgpu::BufferDescriptor {
                                label: Some("cloth vertices"),
                                size: 4,
                                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                                mapped_at_creation: false,
                            }),
                            4,
                            0,
                        )
                    });
                }
                let entry = &mut self.cloth.buffers[slot];
                if entry.1 < size {
                    let capacity = size.next_power_of_two();
                    entry.0 = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("cloth vertices"),
                        size: capacity,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    entry.1 = capacity;
                    entry.2 = 0;
                }
                // The same contents as this slot holds already (simulated less often than drawn,
                // or held still): not written again.
                if entry.2 != vertices.stamp() {
                    uploads::write_buffer(&self.queue, &entry.0, 0, bytemuck::cast_slice::<ModelVertex, u8>(vertices));
                    entry.2 = vertices.stamp();
                }
            }
            self.cloth.live.push(posed.is_some());
            if let (true, Some(&(key, moves))) = (skinning, motion.get(slot)) {
                let at = [instance.transform[3][0], instance.transform[3][1], instance.transform[3][2]];
                self.moved.skinned(key, slot as u32, place, vertices, at, moves);
            }
            let mut uniform = DrawUniform {
                model: instance.transform,
                bones: [[[0.0, 0.0, 0.0, 1.0], [0.0; 4]]; MAX_BONES],
                materials: model.materials,
                decals: model.decals,
                params: [
                    model.surface.as_ref().map_or(0.0, |s| 1.0 + s.finest_bound()),
                    if posed.is_some() { 1.0 } else { 0.0 },
                    dissolve_uniform(instance.dissolve),
                    place.first as f32,
                ],
                strands: [0.0; 4],
                recolor: [[1.0; 4]; MAX_MATERIALS],
                flash: flash_uniform(instance.flash.uniform()),
                tag: [tags.get(slot).copied().unwrap_or(0), 0, 0, 0],
            };
            let t = &instance.transform;
            let c = model.center;
            let center = [0, 1, 2].map(|r| t[0][r] * c[0] + t[1][r] * c[1] + t[2][r] * c[2] + t[3][r]);
            let to = sub(center, eye);
            let distance = dot(to, to).sqrt();
            let scale = dot([t[0][0], t[0][1], t[0][2]], [t[0][0], t[0][1], t[0][2]]).sqrt();
            let strays = model.far.as_ref().map_or(f32::INFINITY, |level| level.error * scale);
            far.push(strays.is_finite() && integra_model::far::stands_in(strays, distance, tan_half_fov, height));
            far_error.push(strays);
            if let Some(strands) = &model.strands {
                let least = model.far.as_ref().and_then(|f| f.strands).unwrap_or(strands::LEAST_SHARE);
                let share = strands::share(distance, tan_half_fov, height, strands.detail, least);
                // As many as the settings draw; into the shadows only above their share for it.
                let share = share * self.settings.strands;
                let shadow = if self.settings.strands < STRAND_SHADOW_SHARE { 0.0 } else { (share * 0.4).max(least) };
                uniform.strands = [strands.material as f32, share, shadow, 0.0];
            }
            self.strand_shares.push([uniform.strands[1], uniform.strands[2]]);
            for (slot, bone) in uniform.bones.iter_mut().zip(instance.bones.iter()) {
                let (q, t) = (bone.rotation, bone.translation);
                *slot = [[q.x, q.y, q.z, q.w], [t.x, t.y, t.z, 0.0]];
            }
            for &(material, color) in instance.tints.iter() {
                let i = material as usize * MATERIAL_VEC4S;
                if let Some(slot) = uniform.materials.get_mut(i) {
                    // A texture or a groom was baked to average the material's colour: scaled to
                    // average the tint's.
                    let ratio = |k: usize| (color[k] / slot[k].max(1e-4)).min(MAX_RECOLOR);
                    uniform.recolor[material as usize] = [ratio(0), ratio(1), ratio(2), 1.0];
                    *slot = [color[0], color[1], color[2], slot[3]];
                }
                if let Some(slot) = uniform.materials.get_mut(i + 1) {
                    *slot = [color[0] * 0.22, color[1] * 0.22, color[2] * 0.22, slot[3]];
                }
            }
            self.balance.write(&instance.flash, center, &self.local, &mut uniform.recolor);
            let start = slot * DRAW_STRIDE as usize;
            self.draw_bytes[start..start + size_of::<DrawUniform>()].copy_from_slice(bytemuck::bytes_of(&uniform));
        }
        self.draws.buffer.write(&self.queue, 0, &self.draw_bytes);
        if let (true, Some(skin), Some(layout)) = (skinning, &mut self.skin, &self.layouts.draw_skinned) {
            // The frame before's skinned vertices kept under temporal anti-aliasing (its motion).
            let keep = self.temporal.is_some();
            skin.prepare(&self.device, &self.draws.buffer, layout, size_of::<DrawUniform>() as u64, keep);
        }
        (far, far_error)
    }
}
