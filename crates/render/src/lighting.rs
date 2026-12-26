//! How a frame is lit and graded: a key light (the sun, or the moon at night: the one
//! shadow-casting light), up to three extra directional lights, a sky that is both the backdrop
//! and the ambient light, a layer of clouds (in the sky, reflected in water, shadowing the land
//! and dimming the light under them), haze and mist, and the colour grade applied after tone
//! mapping. Outdoors all of it is derived from an atmosphere and a time of day
//! ([`Lighting::outdoors`], `atmosphere.rs`). All colours are linear RGB; light intensities are
//! relative (exposure maps them to the screen).

use integra_math::ease::smoothstep;
use integra_math::vec::{dot, normalize_or_zero};

use crate::atmosphere::{self, Air, Atmosphere, Bearing, Daytime, Outdoors};
use crate::math::Vec3;
use crate::water::WaterOptics;

/// A directional light: `direction` points **towards** the light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectionalLight {
    pub direction: [f32; 3],
    pub color: [f32; 3],
    /// Irradiance on a surface facing the light, as a multiple of `color`.
    pub intensity: f32,
}

/// The sky, drawn behind the scene and lighting it: diffusely (projected onto spherical
/// harmonics) and in reflections. With an [`Air`] it is the atmosphere's: drawn from its lookup
/// tables on `High` (scaled by how far `zenith` and `horizon` were moved off the model's own,
/// as the weather greys them), and lit from it on every tier. Without one, and on `Fallback`
/// always, it is drawn as a gradient: a bright band at the horizon giving way to the `zenith`'s
/// colour, `ground` below the horizon, haze glowing around the key light and warming the horizon
/// on its side. Either way optionally the sun disc, and a layer of clouds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sky {
    /// Radiance looking straight up.
    pub zenith: [f32; 3],
    /// Radiance looking at the horizon.
    pub horizon: [f32; 3],
    /// Radiance from below the horizon (light bounced off the ground).
    pub ground: [f32; 3],
    /// Strength of the glow around the sun (forward scattering in haze); 0 for none.
    pub haze: f32,
    /// Draw the sun disc (bright enough to bloom).
    pub sun_disc: bool,
    pub clouds: Clouds,
    /// The atmosphere and time of day the sky is drawn and lit from; `None` for the gradient
    /// alone (a studio's backdrop).
    pub air: Option<Air>,
}

/// A layer of cumulus and stratocumulus from `altitude` up, drifting with the wind
/// ([`Frame::wind`](crate::Frame)): a field of clouds of every size, from fragments to long
/// banks, with flat shaded bases, heaped sunlit tops, wispy edges and silver linings towards the
/// sun, thinning into the haze at the horizon. Clouds are drawn in the sky and reflected in
/// water, and their shadows drift across the land; under an [`Air`] they grey the ambient light
/// as they cover the sky, and on `High` dim it a little more where their shadows fall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clouds {
    /// How much of the sky they cover, 0 (clear) to 1 (overcast). It wanders around this from
    /// one stretch of sky to the next: some gather cloud, others stay clear.
    pub coverage: f32,
    /// Height of the layer's base (world Y), metres.
    pub altitude: f32,
    /// Size of the clouds' features, metres: a typical cloud spans about half of it, banks
    /// several times it; the layer is 0.8 of it deep (the tallest clouds).
    pub size: f32,
    /// How dark their shadows are on the land, 0 (none) to 1.
    pub shadows: f32,
    /// A storm's deck of cloud hanging low under them over one place (none: [`Storm::NONE`]).
    pub storm: Storm,
}

impl Clouds {
    pub const NONE: Clouds = Clouds { coverage: 0.0, altitude: 600.0, size: 450.0, shadows: 0.0, storm: Storm::NONE };
}

/// How many flashes of lightning a [`Storm`]'s deck is lit by from within at once.
pub const STORM_GLOWS: usize = 4;

/// A storm's deck of cloud (a boss's black cloud, a thunderstorm called down over a place): a slab
/// of dark cloud far lower than the sky's layer, its underside `base` (world Y) hanging in lumps
/// up to `relief` metres lower, over `centre` out to `reach` metres and torn open from there out
/// to `hole` (a storm breaking up), its rim ragged over `edge` metres, hanging lower and darker over
/// its heart (`heart`, `sink`, `heart_dark`: where it was called). Its underside is banded in
/// rolls wheeling round its centre (`spin`) and hangs in pouches that churn; lit from below by
/// the sky's light off the ground and by what glows under its middle (a court's lamps: `under`),
/// silvered where it is thin (its rim, the rim of its tear) by the key light behind it, and lit
/// from within by up to [`STORM_GLOWS`] flashes of lightning inside it ([`Glow`]), the pouches
/// dark against the light coming through the thinner cloud between them. Under it, sheets of rain
/// grey the sky towards the horizon (`rain`). Drawn over the sky and its clouds (it is lower; the
/// clouds behind it are not marched where it covers the sky), reflected in water, on every tier:
/// a few lookups of noise for each pixel of sky it covers (storm.wgsl).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Storm {
    /// Over where (world x, z), and its underside's height (world Y), metres.
    pub centre: [f32; 2],
    pub base: f32,
    /// How deep the deck is over its underside, metres (what a shelf's face shows).
    pub thickness: f32,
    /// How far it reaches from its centre, and how far its tear has opened (0: none), metres.
    pub reach: f32,
    pub hole: f32,
    /// How wide its ragged rim is, metres.
    pub edge: f32,
    /// How far its pouches hang below `base`, metres.
    pub relief: f32,
    /// The size of its rolls and pouches, metres.
    pub size: f32,
    /// How bright it is lit from below, as a share of the sky's light it hides (a storm's deck by
    /// night: a third of it, the dark of the sky gone darker).
    pub albedo: [f32; 3],
    /// What lights its underside from below round its centre (linear RGB, as bright as a sky's
    /// light: a lit town's or court's glow); 0 for none.
    pub under: [f32; 3],
    /// How fast it wheels round its centre, radians a second.
    pub spin: f32,
    /// How thick the sheets of rain under it are, 0..1.
    pub rain: f32,
    /// The key light over it (linear RGB times its intensity: the moon over a storm by night, not
    /// dimmed as the light under it is), which silvers it where it is thin.
    pub above: [f32; 3],
    /// Its heart over its centre (a storm's lowering over where it was called): out to `heart`
    /// metres (0: none) its underside hangs `sink` metres lower, darker by `heart_dark` (0..1).
    pub heart: f32,
    pub sink: f32,
    pub heart_dark: f32,
    pub glows: [Glow; STORM_GLOWS],
}

impl Storm {
    pub const NONE: Storm = Storm {
        centre: [0.0; 2],
        base: 0.0,
        thickness: 0.0,
        reach: 0.0,
        hole: 0.0,
        edge: 0.0,
        relief: 0.0,
        size: 1.0,
        albedo: [0.0; 3],
        under: [0.0; 3],
        spin: 0.0,
        rain: 0.0,
        above: [0.0; 3],
        heart: 0.0,
        sink: 0.0,
        heart_dark: 0.0,
        glows: [Glow::NONE; STORM_GLOWS],
    };

    /// Whether there is any of it to draw.
    pub fn drawn(&self) -> bool {
        self.reach > self.hole && self.reach > 0.0
    }
}

/// A flash of lightning inside a [`Storm`]'s deck, lighting the cloud round it from within:
/// where (world x, z, in the deck a third of the way up it), how far its light spreads through
/// the cloud (metres) and how bright it is (0: none; the light a lightning flash fills the sky
/// with is 1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glow {
    pub at: [f32; 2],
    pub radius: f32,
    pub intensity: f32,
}

impl Glow {
    pub const NONE: Glow = Glow { at: [0.0; 2], radius: 1.0, intensity: 0.0 };
}

/// The air near the ground: haze and mist. Haze is everywhere, thinning slowly with height (by e
/// every `atmosphere::HAZE_HEIGHT`); under an [`Air`] it is part of the atmosphere, made of its
/// aerosols, so it is lit, coloured and reddens the low sun as they do; without one it scatters
/// blue more than red, so distant ridges turn bluer and lighter, towards the horizon's colour.
/// Mist is thick low down, thinning fast upwards, so valleys and lakes hold it while the peaks
/// stand clear; it is grey-white and glows looking towards the sun (on `High` with volumetric
/// light, in shafts where the shadow map lets the sun through).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    /// Haze density per metre at height 0 (for green light; red goes further, blue less far).
    pub haze: f32,
    /// Mist density per metre at `height`; 0 for no mist.
    pub density: f32,
    /// World Y where the mist's density is `density`.
    pub height: f32,
    /// How fast the mist thins upwards: density falls by e every `1 / falloff` metres (0: the
    /// same everywhere).
    pub falloff: f32,
    /// How much the mist glows with sunlight looking towards the sun (0 none).
    pub sun_glow: f32,
    /// Its top seen from above as a sea of cloud (none: [`Deck::NONE`]).
    pub deck: Deck,
}

impl Fog {
    pub const NONE: Fog = Fog { haze: 0.0, density: 0.0, height: 0.0, falloff: 0.0, sun_glow: 0.0, deck: Deck::NONE };

    /// Mist of the same density everywhere, without haze.
    pub fn uniform(density: f32) -> Fog {
        Fog { haze: 0.0, density, height: 0.0, falloff: 0.0, sun_glow: 0.3, deck: Deck::NONE }
    }
}

/// The mist's deck: its top seen from above as a sea of cloud, as from a peak over valleys filled
/// with it at sunrise. Billows of cloud heaped up to `relief` metres over `height` (world Y), the
/// broad ones `size` metres across with smaller heaps on them, solid under them: what lies under
/// it is hidden, what stands up through it (a ridge, a tower) rises out of it softly. Round a
/// clearing (`clear`: x, z and a radius in metres; a radius of 0 for none) it sinks away, so a
/// massif's own play space keeps its air however low it lies. Lit by the key light (a low sun
/// lights the billows' crowns and lays their long shadows over the next), by the sky (cool in
/// their shadows) and glowing looking towards the light; seen only from above its crowns. Drawn
/// over every surface it covers and the sky below the horizon (common.wgsl `deck_meet`): a few
/// lookups of noise for each pixel it covers, nothing for one it does not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deck {
    /// World Y the billows heap up from.
    pub height: f32,
    /// How high they heap over it, metres; 0 for no deck.
    pub relief: f32,
    /// How far across the broad ones are, metres.
    pub size: f32,
    /// Where it sinks away: x, z and a radius, metres (a radius of 0: nowhere).
    pub clear: [f32; 3],
}

impl Deck {
    pub const NONE: Deck = Deck { height: 0.0, relief: 0.0, size: 100.0, clear: [0.0; 3] };
}

/// The colour grade: exposure, white balance, [`crate::ToneMapping`] (AgX by default),
/// saturation and vignette. At night (`night`) dim light is seen as a
/// dark-adapted eye sees it, greyer and bluer, while bright light keeps its colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grade {
    /// Exposure in stops (EV): +1 doubles the light.
    pub exposure: f32,
    /// White balance: positive warms (towards amber), negative cools (towards blue).
    pub temperature: f32,
    /// Positive towards green, negative towards magenta.
    pub tint: f32,
    /// AgX only. 1 neutral; above 1 steeper (punchier) tone curve.
    pub contrast: f32,
    /// 1 neutral; 0 grey.
    pub saturation: f32,
    /// How much of what is brighter than white bleeds around it (0..1; around 0.15 is a clean lens
    /// in clear air).
    pub bloom: f32,
    /// Darkening towards the corners (0 none).
    pub vignette: f32,
    /// How dark-adapted the eye is (0 by day, 1 deep in the night): dim light (moonlit ground,
    /// the night sky) loses up to [`NIGHT_DESATURATE`] of its saturation and its white balance
    /// cools by up to [`NIGHT_COOL`] (scotopic vision: the rods see no colour and are most
    /// sensitive to blue), while light bright enough for the cones (a fire, a lamp, a lit window,
    /// lightning) keeps its colour and its balance: see `night_dim` in `tone.wgsl`.
    pub night: f32,
}

/// At full [`Grade::night`]: the share of saturation dim light loses, and how far its white
/// balance cools (a dark-adapted eye's blue shift).
pub const NIGHT_DESATURATE: f32 = 0.4;
pub const NIGHT_COOL: f32 = 0.3;

impl Default for Grade {
    fn default() -> Grade {
        Grade {
            exposure: -0.35,
            temperature: 0.12,
            tint: 0.0,
            contrast: 1.22,
            saturation: 1.18,
            bloom: 0.14,
            vignette: 0.25,
            night: 0.0,
        }
    }
}

/// Everything about light in a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lighting {
    /// The key light; the only one that casts shadows.
    pub sun: DirectionalLight,
    /// Extra lights (fill, rim), without shadows. At most three are used.
    pub lights: [Option<DirectionalLight>; 3],
    pub sky: Sky,
    pub fog: Fog,
    /// Shadows are drawn up to this distance from the camera at most, metres: what the scene
    /// needs (a close-up, sharper for a short reach). The renderer's settings cap it
    /// ([`Settings::shadow_distance`](crate::Settings)); [`f32::INFINITY`] leaves it to them.
    pub shadow_distance: f32,
    /// Strength of the stylised rim light materials ask for (0 turns it off).
    pub rim: f32,
    /// Strength of screen-space ambient occlusion (0..1).
    pub ambient_occlusion: f32,
    /// World radius of ambient occlusion, metres.
    pub occlusion_radius: f32,
    /// The cinematographer's eye light: a soft source just above and beside the lens that only
    /// glossy coats (`coat` materials: eyes) reflect, so eyes carry a catchlight wherever the
    /// camera is. Peak brightness of the catchlight (0 off; about 1 reads as a white glint).
    pub eye_light: f32,
    /// How far into the evening it is for the lamps, 0 (by day: lamps unlit, their glow dark) to
    /// 1 (lit: lanterns, braziers and windows glowing). Callers light their lamps by it
    /// ([`Lamp`](crate::Lamp)s at this share of their light); the renderer glows lamps' and
    /// windows' surfaces by it.
    pub lamps: f32,
    pub grade: Grade,
    /// How water looks: its colour in depth, its waves, foam and wet band (drawn with
    /// [`Reflections`](crate::Reflections) on).
    pub water: WaterOptics,
    /// How much of the flat ground's hollows the last rain left standing in, 0 (none) to 1 (all of
    /// them): puddles that mirror what is round them, in earth, sand and between paving stones,
    /// the ground damp about them.
    pub puddles: f32,
}

impl Lighting {
    /// Outdoors in daylight ([`Lighting::outdoors`]): the sun at `sun_direction` (towards the
    /// sun) in Earth's clear air, fair-weather clouds and a little haze and mist in the low
    /// ground.
    pub fn daylight(sun_direction: [f32; 3]) -> Lighting {
        Lighting::outdoors(&Outdoors::fair(Daytime::sun_at(Bearing::of(sun_direction))))
    }

    /// A photo studio, for looking at models: a key light (casting shadows) above and to the
    /// right of the camera, a soft cool fill from the left, a rim light from behind, all under
    /// a neutral grey backdrop. Directions are in camera-relative terms for a camera on +Z
    /// looking at −Z; put a ground plane under the model to catch the shadows.
    pub fn studio() -> Lighting {
        Lighting {
            sun: DirectionalLight { direction: [0.75, 0.62, 0.45], color: [1.0, 0.96, 0.9], intensity: 3.0 },
            lights: [
                Some(DirectionalLight { direction: [-0.8, 0.2, 0.6], color: [0.8, 0.87, 1.0], intensity: 0.35 }),
                Some(DirectionalLight { direction: [-0.45, 0.5, -0.75], color: [0.95, 0.97, 1.0], intensity: 1.8 }),
                None,
            ],
            sky: Sky {
                zenith: [0.07, 0.072, 0.078],
                horizon: [0.13, 0.13, 0.135],
                ground: [0.04, 0.04, 0.042],
                haze: 0.0,
                sun_disc: false,
                clouds: Clouds::NONE,
                air: None,
            },
            fog: Fog::NONE,
            shadow_distance: 14.0,
            rim: 0.4,
            ambient_occlusion: 0.9,
            occlusion_radius: 0.4,
            eye_light: 0.6,
            lamps: 0.0,
            grade: Grade { vignette: 0.15, bloom: 0.08, ..Grade::default() },
            water: WaterOptics::CLEAR,
            puddles: 0.0,
        }
    }

    /// Character portrait lighting, as character-select screens and photo studios light people:
    /// a warm key (casting shadows) high and to the camera's right, giving the face its shape
    /// with a small triangle of light on the far cheek; a cool fill from the left about a third
    /// as bright, so shadows stay open; two rim lights (kickers) from behind on both sides that
    /// draw the silhouette, hair and shoulders out of the backdrop; a dim neutral backdrop with
    /// a warm floor bounce; and the eye light, a catchlight in every eye. Camera-relative, for
    /// a camera on +Z looking at −Z (turn the model, not the camera, to see it from around).
    pub fn portrait() -> Lighting {
        Lighting {
            sun: DirectionalLight { direction: [0.5, 0.62, 0.6], color: [1.0, 0.94, 0.86], intensity: 3.1 },
            lights: [
                Some(DirectionalLight { direction: [-0.78, 0.12, 0.62], color: [0.78, 0.86, 1.0], intensity: 0.75 }),
                Some(DirectionalLight { direction: [0.72, 0.38, -0.58], color: [1.0, 0.9, 0.8], intensity: 2.4 }),
                Some(DirectionalLight { direction: [-0.7, 0.5, -0.52], color: [0.78, 0.87, 1.0], intensity: 2.0 }),
            ],
            sky: Sky {
                zenith: [0.075, 0.078, 0.088],
                horizon: [0.1, 0.1, 0.108],
                ground: [0.06, 0.05, 0.042],
                haze: 0.0,
                sun_disc: false,
                clouds: Clouds::NONE,
                air: None,
            },
            fog: Fog::NONE,
            shadow_distance: 14.0,
            rim: 0.35,
            ambient_occlusion: 0.9,
            occlusion_radius: 0.35,
            eye_light: 1.0,
            lamps: 0.0,
            grade: Grade { vignette: 0.18, bloom: 0.1, contrast: 1.12, saturation: 1.08, ..Grade::default() },
            water: WaterOptics::CLEAR,
            puddles: 0.0,
        }
    }
}

impl Outdoors {
    /// A fair day at `time` in Earth's clear air: fair-weather clouds, a little haze and mist in
    /// the low ground, the default grade.
    pub fn fair(time: Daytime) -> Outdoors {
        Outdoors {
            time,
            atmosphere: Atmosphere::CLEAR,
            clouds: Clouds { coverage: 0.4, altitude: 1000.0, size: 1100.0, shadows: 0.4, storm: Storm::NONE },
            fog: Fog { haze: 0.0011, density: 0.0014, height: 0.0, falloff: 0.07, sun_glow: 0.22, deck: Deck::NONE },
            grade: Grade {
                exposure: -0.45,
                temperature: 0.05,
                tint: 0.0,
                contrast: 1.14,
                saturation: 1.05,
                bloom: 0.16,
                vignette: 0.22,
                night: 0.0,
            },
            puddles: 0.0,
        }
    }
}

impl Default for Lighting {
    fn default() -> Lighting {
        Lighting::daylight([0.55, 0.62, 0.42])
    }
}

/// Sky radiance in direction `d` (unit) as the ambient light sees it, without the sun disc: the
/// atmosphere's ([`atmosphere::sky_radiance`]) under an [`Air`], else the gradient.
pub(crate) fn sky_radiance(lighting: &Lighting, d: Vec3) -> Vec3 {
    atmosphere::sky_radiance(&lighting.sky, lighting.fog.haze, d).unwrap_or_else(|| gradient_radiance(lighting, d))
}

/// The gradient sky's radiance in direction `d` (unit), without the sun disc and clouds. Must
/// match `gradient_sky_steady` in common.wgsl.
fn gradient_radiance(lighting: &Lighting, d: Vec3) -> Vec3 {
    let sky = &lighting.sky;
    let up = d[1].max(0.0);
    let t = 1.0 - (1.0 - up).powi(3);
    let below = smoothstep(0.0, 0.12, -d[1]);
    let sun = normalize_or_zero(lighting.sun.direction);
    let cos_s = dot(d, sun);
    let rayleigh = 0.82 + 0.32 * cos_s * cos_s;
    let glow = phase_hg(cos_s, 0.72) + 0.25 * phase_hg(cos_s, 0.94);
    let flat = |v: Vec3| normalize_or_zero([v[0] + 1e-5, 0.0, v[2]]);
    let side = 0.5 + 0.5 * dot(flat(d), flat(sun));
    let band = (1.0 - t).powi(4) * side * side;
    let sun_color = lighting.sun.color.map(|c| c * lighting.sun.intensity);
    [0, 1, 2].map(|i| {
        let c = sky.horizon[i] + (sky.zenith[i] - sky.horizon[i]) * t * rayleigh;
        let c = c + (sky.ground[i] - c) * below;
        c + sun_color[i] * sky.haze * (glow + band * 0.06) * (1.0 - below)
    })
}

/// Henyey-Greenstein phase function.
fn phase_hg(cos_angle: f32, g: f32) -> f32 {
    (1.0 - g * g) / (4.0 * std::f32::consts::PI * (1.0 + g * g - 2.0 * g * cos_angle).max(1e-4).powf(1.5))
}

/// The sky's diffuse light as order-2 spherical harmonics, convolved with the cosine lobe and
/// divided by π, with the basis constants folded in: evaluating them at a normal (see
/// `sh_irradiance` in common.wgsl) gives the light a white diffuse surface reflects.
pub(crate) fn sky_harmonics(lighting: &Lighting) -> [[f32; 4]; 9] {
    atmosphere::sky_harmonics(&lighting.sky, lighting.fog.haze)
        .unwrap_or_else(|| project_sky(|d, _, _| gradient_radiance(lighting, d)))
}

pub(crate) const THETA: usize = 24;
pub(crate) const PHI: usize = 48;

/// Sample one direction per cell of the equirectangular grid, starting at +X towards +Z.
pub(crate) fn project_sky(sample: impl Fn(Vec3, usize, usize) -> Vec3) -> [[f32; 4]; 9] {
    let mut coefficients = [[0.0f32; 3]; 9];
    let pi = std::f32::consts::PI;
    for i in 0..THETA {
        let theta = (i as f32 + 0.5) / THETA as f32 * pi;
        let weight = theta.sin() * (pi / THETA as f32) * (2.0 * pi / PHI as f32);
        for j in 0..PHI {
            let phi = (j as f32 + 0.5) / PHI as f32 * 2.0 * pi;
            let d = [theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin()];
            let l = sample(d, j, i);
            let (x, y, z) = (d[0], d[1], d[2]);
            let basis = [
                0.282095,
                0.488603 * y,
                0.488603 * z,
                0.488603 * x,
                1.092548 * x * y,
                1.092548 * y * z,
                0.315392 * (3.0 * z * z - 1.0),
                1.092548 * x * z,
                0.546274 * (x * x - y * y),
            ];
            for (c, b) in coefficients.iter_mut().zip(basis) {
                for k in 0..3 {
                    c[k] += l[k] * b * weight;
                }
            }
        }
    }
    // Cosine-lobe convolution (A0 = π, A1 = 2π/3, A2 = π/4), divided by π, times the basis
    // constant the shader leaves out.
    let band = [1.0, 2.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 0.25, 0.25, 0.25, 0.25, 0.25];
    let constant = [0.282095, 0.488603, 0.488603, 0.488603, 1.092548, 1.092548, 0.315392, 1.092548, 0.546274];
    let mut out = [[0.0; 4]; 9];
    for i in 0..9 {
        for k in 0..3 {
            out[i][k] = coefficients[i][k] * band[i] * constant[i];
        }
    }
    out
}

/// Only the inputs used by `sky_radiance`: the clouds' shape, the mist, grading and the camera do
/// not affect diffuse sky light. Keep the projection until one of these inputs changes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SkyKey {
    sun: DirectionalLight,
    colors: [Vec3; 3],
    haze: f32,
    air: Option<Air>,
    ground_haze: f32,
    coverage: f32,
}

impl SkyKey {
    fn of(lighting: &Lighting) -> Self {
        Self {
            sun: lighting.sun,
            colors: [lighting.sky.zenith, lighting.sky.horizon, lighting.sky.ground],
            haze: lighting.sky.haze,
            air: lighting.sky.air,
            ground_haze: lighting.fog.haze,
            coverage: lighting.sky.clouds.coverage,
        }
    }
}

#[derive(Default)]
pub(crate) struct SkyHarmonics {
    key: Option<SkyKey>,
    coefficients: [[f32; 4]; 9],
}

impl SkyHarmonics {
    pub(crate) fn get(&mut self, lighting: &Lighting) -> [[f32; 4]; 9] {
        let key = SkyKey::of(lighting);
        if self.key != Some(key) {
            self.coefficients = sky_harmonics(lighting);
            self.key = Some(key);
        }
        self.coefficients
    }
}

/// White-balance multipliers for a temperature and tint (small shifts, normalised to keep
/// luminance).
pub(crate) fn white_balance(temperature: f32, tint: f32) -> [f32; 3] {
    let t = temperature.clamp(-1.0, 1.0);
    let g = tint.clamp(-1.0, 1.0);
    let m = [1.0 + 0.18 * t - 0.05 * g, 1.0 + 0.1 * g, 1.0 - 0.22 * t - 0.05 * g];
    let luma = 0.2126 * m[0] + 0.7152 * m[1] + 0.0722 * m[2];
    m.map(|c| c / luma)
}

/// What a night grade does to dim light: the white balance's change at full dimness (a ratio
/// to `grade`'s own, rgb) and the share of saturation lost (w), for `night_dim` in `tone.wgsl`.
pub(crate) fn night_dim(grade: &Grade) -> [f32; 4] {
    let night = grade.night.clamp(0.0, 1.0);
    let day = white_balance(grade.temperature, grade.tint);
    let cool = white_balance(grade.temperature - NIGHT_COOL * night, grade.tint);
    [cool[0] / day[0], cool[1] / day[1], cool[2] / day[2], NIGHT_DESATURATE * night]
}
