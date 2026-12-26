//! The air as physics has it: a planet's atmosphere (air molecules, aerosols, ozone, and a dense
//! haze lying low over the ground), the sun and the moon above it, and everything a frame's light
//! is derived from them by ([`Lighting::outdoors`]): the key light's colour and strength, the
//! sky's colours, the ambient light, the exposure and the night's grade. One model, so a time of
//! day is a sun's [`Bearing`] and nothing else: no colours are matched by hand per time.
//!
//! - **The medium** (Hillaire, "A Scalable and Production Ready Sky and Atmosphere Rendering
//!   Technique", 2020): Rayleigh scattering ([`Atmosphere::rayleigh`] times Earth's), aerosols
//!   ([`Atmosphere::turbidity`] times a clear day's, scattering [`Atmosphere::aerosol`] of what
//!   they stop and forward by [`Atmosphere::anisotropy`]), ozone absorbing in a band high up
//!   ([`Atmosphere::ozone`]: the blue of the blue hour), and the ground haze: [`Fog::haze`] per
//!   metre at height 0, thinning by e every [`HAZE_HEIGHT`], made of the same aerosols. Dusty
//!   air is turbid with an aerosol that drinks blue; humid air is turbid and white; crisp air
//!   is clear; a misty wood holds its mist ([`Fog::density`]) low.
//! - **On the CPU** (here): small tables of the transmittance and of multiple scattering, and the
//!   sky's radiance in any direction, single scattering plus Hillaire's multiple-scattering term.
//!   They give the key light (sunlight or moonlight through the air), the analytic sky's
//!   colours ([`Sky::zenith`], [`Sky::horizon`], [`Sky::ground`]: what `Fallback` draws), the
//!   ambient light's spherical harmonics on every tier, and the exposure.
//! - **On the GPU** (`High`, `air.rs`): the same model in lookup tables (transmittance,
//!   multiple scattering, sky view, aerial perspective), and the volumetric light (`air.rs`).
//!   The GPU samples it more finely than the CPU does (`Sampling`: the CPU's tables are rebuilt
//!   within a frame when the air changes), and a test holds the CPU's light within reach of what
//!   the GPU's sampling gives.
//! - **Night**: the moon is a second light in the same air ([`Daytime::moon`]), dimmer by
//!   [`LUNAR`]; when the sun is down it becomes the key light (the one that casts shadows), the
//!   night sky glows faintly of its own ([`NIGHT_GLOW`]) and the stars come out. The exposure
//!   adapts ([`ADAPTATION`]) but not all the way, so dusk and night read darker than the day,
//!   with a cooler, less saturated grade, against which warm lamps read; once the lamps are lit
//!   ([`Lighting::lamps`], by the sun's elevation) the exposure is held a little darker still.
//!
//! The model's tables are kept for the last few airs asked for ([`model`]), so asking for the
//! same air every frame costs a lookup; a moving sun costs only the sky's sampling.

use std::sync::{Arc, Mutex, OnceLock};

use integra_math::ease::smoothstep;
use integra_math::vec::{dot, normalize_or_zero};

use crate::lighting::{Clouds, DirectionalLight, Fog, Grade, Lighting, Sky};
use crate::math::Vec3;

/// Where a body stands in the sky, degrees: `elevation` above the horizon, `azimuth` clockwise
/// from north (−Z) through east (+X).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bearing {
    pub elevation: f32,
    pub azimuth: f32,
}

impl Bearing {
    /// The unit direction towards it.
    pub fn direction(self) -> [f32; 3] {
        let (e, a) = (self.elevation.to_radians(), self.azimuth.to_radians());
        [a.sin() * e.cos(), e.sin(), -a.cos() * e.cos()]
    }

    /// The bearing of direction `d` (any length).
    pub fn of(d: [f32; 3]) -> Bearing {
        let d = normalize_or_zero(d);
        Bearing { elevation: d[1].clamp(-1.0, 1.0).asin().to_degrees(), azimuth: d[0].atan2(-d[2]).to_degrees() }
    }
}

/// A time of day: where the sun and the moon stand, and how much of the moon is lit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Daytime {
    pub sun: Bearing,
    pub moon: Bearing,
    /// 0 a new moon, 1 a full one.
    pub moon_light: f32,
}

impl Daytime {
    /// The sun at `sun`, a half moon low on the other side of the sky.
    pub fn sun_at(sun: Bearing) -> Daytime {
        Daytime { sun, moon: Bearing { elevation: 20.0, azimuth: sun.azimuth + 180.0 }, moon_light: 0.5 }
    }
}

/// A planet's air, relative to Earth's on a clear day (all 1, aerosols scattering
/// [`Atmosphere::CLEAR`]'s share): see the module documentation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Atmosphere {
    /// Rayleigh scattering (air molecules: the sky's blue, the sunset's red), times Earth's.
    pub rayleigh: f32,
    /// Aerosols (dust, salt, droplets: the sky's whiteness near the sun and the horizon), times a
    /// clear day's.
    pub turbidity: f32,
    /// The share of the light the aerosols and the ground haze stop that they scatter, per
    /// channel (the rest they absorb): white for droplets, lower in blue for dust.
    pub aerosol: [f32; 3],
    /// How far forward the aerosols scatter (Henyey-Greenstein g, 0..1): the glow around the sun.
    pub anisotropy: f32,
    /// Ozone, times Earth's: the deep blue overhead at dusk.
    pub ozone: f32,
    /// The ground's albedo as the sky sees it (the light it bounces up into the air).
    pub ground: [f32; 3],
}

impl Atmosphere {
    /// Earth's on a clear day.
    pub const CLEAR: Atmosphere = Atmosphere {
        rayleigh: 1.0,
        turbidity: 1.0,
        aerosol: [0.9, 0.9, 0.9],
        anisotropy: 0.8,
        ozone: 1.0,
        ground: [0.25, 0.25, 0.22],
    };
}

/// What a sky is drawn from on `High` and lit from on every tier: an atmosphere and a time of
/// day ([`Sky::air`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Air {
    pub atmosphere: Atmosphere,
    pub time: Daytime,
}

/// Everything [`Lighting::outdoors`] derives a frame's light from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outdoors {
    pub time: Daytime,
    pub atmosphere: Atmosphere,
    pub clouds: Clouds,
    /// The ground haze (`haze`, part of the atmosphere) and the mist.
    pub fog: Fog,
    /// The look's own grade; the exposure adapts on top of `grade.exposure`.
    pub grade: Grade,
    /// How much of the ground's hollows stands under water ([`Lighting::puddles`]).
    pub puddles: f32,
}

/// Earth's radius, km.
pub(crate) const GROUND_RADIUS: f32 = 6360.0;
/// Where the atmosphere ends, km from the planet's centre.
pub(crate) const TOP_RADIUS: f32 = 6460.0;
/// Scale heights, km: density falls by e every so much.
pub(crate) const RAYLEIGH_HEIGHT: f32 = 8.0;
pub(crate) const MIE_HEIGHT: f32 = 1.2;
/// The ground haze's scale height, km (`HAZE_FALLOFF` in common.wgsl is its inverse in metres).
pub(crate) const HAZE_HEIGHT: f32 = 0.25;
/// How much of the ground haze the sky and the sunlight go through, against all of it lying
/// between the eye and the land: haze is drawn thicker over the land than it would be overhead,
/// so near and far separate while the sky stays blue and the sun bright. Must match
/// `HAZE_SKY_SHARE` in air.wgsl.
pub(crate) const HAZE_SKY_SHARE: f32 = 0.2;
/// Ozone's band: its peak's altitude and its half-width, km.
pub(crate) const OZONE_CENTRE: f32 = 25.0;
pub(crate) const OZONE_WIDTH: f32 = 15.0;
/// Earth's Rayleigh scattering at sea level, per km.
const EARTH_RAYLEIGH: Vec3 = [5.802e-3, 13.558e-3, 33.1e-3];
/// A clear day's aerosol extinction at sea level, per km.
const EARTH_AEROSOL: f32 = 4.44e-3;
/// Ozone's absorption at its peak, per km.
const EARTH_OZONE: Vec3 = [0.65e-3, 1.881e-3, 0.085e-3];
/// The sun's irradiance above the air (relative units, as [`DirectionalLight`]'s).
pub(crate) const SOLAR: Vec3 = [7.0, 7.0, 7.0];
/// A full moon's irradiance above the air, as a share of the sun's (stylised: brighter than
/// Earth's, so the night is lit rather than black).
pub(crate) const LUNAR: f32 = 0.004;
/// The night sky's own radiance (airglow, unresolved stars), added to the sky everywhere above
/// the horizon.
pub(crate) const NIGHT_GLOW: Vec3 = [0.0011, 0.0016, 0.0032];
/// The altitude the derived light is taken at, km (a valley's floor).
const VIEW_ALTITUDE: f32 = 0.02;
/// The angular radius of the sun's disc, radians: how far it sinks before the planet hides it.
pub(crate) const DISC_RADIUS: f32 = 0.0047;
/// How much of the change of light the exposure follows (1: every scene as bright as a clear
/// noon; 0: none).
const ADAPTATION: f32 = 0.72;
/// The most the exposure is lifted, stops.
const MOST_LIFT: f32 = 6.5;
/// How much darker, stops, the exposure is held once the lamps are lit ([`Lighting::lamps`]):
/// the blue hour kept dark enough for warm lamps and windows to read against it.
const LAMPLIT_DARKEN: f32 = 1.5;
/// The key light switches from the sun to the moon this far below the horizon, degrees; the
/// moon's light then grows over [`MOON_RISE`] more degrees of the sun's setting.
const MOON_KEY: f32 = -1.0;
const MOON_RISE: f32 = 6.0;
/// The sun's elevations, degrees, over which the lamps are lit as it sets ([`Lighting::lamps`]):
/// unlit above the first, fully lit below the second.
const LAMPS_UNLIT: f32 = 6.0;
const LAMPS_LIT: f32 = -2.0;

// ---- the medium -----------------------------------------------------------------------------

/// The atmosphere as coefficients, per km at the bottom of each layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Medium {
    pub(crate) rayleigh: Vec3,
    /// Aerosols' scattering and their (grey) extinction.
    pub(crate) mie_scatter: Vec3,
    pub(crate) mie_extinction: f32,
    pub(crate) ozone: Vec3,
    /// The ground haze's (grey) extinction at height 0.
    pub(crate) haze: f32,
    pub(crate) albedo: Vec3,
    pub(crate) g: f32,
    pub(crate) ground: Vec3,
}

impl Medium {
    pub(crate) fn of(atmosphere: &Atmosphere, haze_per_metre: f32) -> Medium {
        let a = atmosphere;
        let positive = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        let albedo = a.aerosol.map(|c| positive(c).min(1.0));
        let mie = EARTH_AEROSOL * positive(a.turbidity);
        Medium {
            rayleigh: EARTH_RAYLEIGH.map(|c| c * positive(a.rayleigh)),
            mie_scatter: albedo.map(|c| c * mie),
            mie_extinction: mie,
            ozone: EARTH_OZONE.map(|c| c * positive(a.ozone)),
            haze: positive(haze_per_metre) * 1000.0,
            albedo,
            g: a.anisotropy.clamp(0.0, 0.95),
            ground: a.ground.map(|c| positive(c).min(1.0)),
        }
    }

    /// Scattering by molecules, by aerosols and haze, and the total extinction at altitude `h`
    /// (km), as the sky and the sunlight see it (with [`HAZE_SKY_SHARE`] of the haze).
    fn at(&self, h: f32) -> (Vec3, Vec3, Vec3) {
        let h = h.max(0.0);
        let r = (-h / RAYLEIGH_HEIGHT).exp();
        let m = (-h / MIE_HEIGHT).exp();
        let z = hazy(h);
        let o = (1.0 - (h - OZONE_CENTRE).abs() / OZONE_WIDTH).max(0.0);
        let rayleigh = self.rayleigh.map(|c| c * r);
        let aerosol = [0, 1, 2].map(|i| self.mie_scatter[i] * m + self.haze * self.albedo[i] * z);
        let grey = self.mie_extinction * m + self.haze * z;
        let extinction = [0, 1, 2].map(|i| rayleigh[i] + grey + self.ozone[i] * o);
        (rayleigh, aerosol, extinction)
    }
}

/// What of a haze of 1 at the ground the sky and the sunlight see at altitude `h`, km.
fn hazy(h: f32) -> f32 {
    (-h.max(0.0) / HAZE_HEIGHT).exp() * HAZE_SKY_SHARE
}

/// Distance from radius `r` along a ray whose cosine from the zenith is `mu` to the top of the
/// atmosphere, and to the ground if the ray meets it.
fn boundaries(r: f32, mu: f32) -> (f32, Option<f32>) {
    let disc_top = r * r * (mu * mu - 1.0) + TOP_RADIUS * TOP_RADIUS;
    let top = -r * mu + disc_top.max(0.0).sqrt();
    let disc_ground = r * r * (mu * mu - 1.0) + GROUND_RADIUS * GROUND_RADIUS;
    let ground = (mu < 0.0 && disc_ground >= 0.0).then(|| (-r * mu - disc_ground.sqrt()).max(0.0));
    (top.max(0.0), ground)
}

/// How much of the sun's disc stands above the horizon seen from radius `r` at a zenith cosine
/// `mu` (0..1).
pub(crate) fn visible(r: f32, mu: f32) -> f32 {
    let horizon = -(1.0 - (GROUND_RADIUS / r).powi(2)).max(0.0).sqrt();
    smoothstep(-DISC_RADIUS, DISC_RADIUS, mu - horizon)
}

/// Henyey-Greenstein phase function.
fn phase_hg(cos_angle: f32, g: f32) -> f32 {
    (1.0 - g * g) / (4.0 * std::f32::consts::PI * (1.0 + g * g - 2.0 * g * cos_angle).max(1e-4).powf(1.5))
}

fn phase_rayleigh(cos_angle: f32) -> f32 {
    3.0 / (16.0 * std::f32::consts::PI) * (1.0 + cos_angle * cos_angle)
}

fn luminance(c: Vec3) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The tables' height axis: 0..1 to km above the ground (dense low down, where the haze is).
/// Must match `air_height` in air.wgsl.
pub(crate) fn height_of(v: f32) -> f32 {
    (TOP_RADIUS - GROUND_RADIUS) * v.powi(4)
}

fn v_of_height(h: f32) -> f32 {
    (h / (TOP_RADIUS - GROUND_RADIUS)).clamp(0.0, 1.0).sqrt().sqrt()
}

/// The transmittance table's direction axis: 0..1 to the zenith cosine (dense at the horizon).
/// Must match `air_mu` in air.wgsl.
pub(crate) fn mu_of(u: f32) -> f32 {
    let x = 2.0 * u - 1.0;
    x * x.abs()
}

fn u_of_mu(mu: f32) -> f32 {
    0.5 + 0.5 * mu.signum() * mu.abs().sqrt()
}

// ---- the model's tables ---------------------------------------------------------------------

const T_HEIGHTS: usize = 32;
const T_DIRECTIONS: usize = 64;
const MS_HEIGHTS: usize = 16;
const MS_SUNS: usize = 16;

/// How finely the model is integrated: steps along a ray for the transmittance table, rays over
/// the sphere and steps along each for the multiple-scattering table, and steps along a view ray
/// of the sky.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sampling {
    transmittance_steps: usize,
    multiple_rays: usize,
    multiple_steps: usize,
    sky_steps: usize,
}

/// The CPU's: coarser than the GPU's (`GPU`) where that costs, so a change of the air (a weather
/// coming in, the haze moving past its key: `haze_key`) rebuilds the tables within a frame, its
/// tables smaller than the GPU's too. The key light, the analytic sky and the ambient light it
/// gives stay within `CPU_AGREES` of what the GPU's sampling of the same model gives (tested).
const CPU: Sampling = Sampling { transmittance_steps: 40, multiple_rays: 32, multiple_steps: 16, sky_steps: 24 };
/// The GPU's (air_luts.wgsl's `TRANSMITTANCE_STEPS`, `MULTIPLE_RAYS`, `MULTIPLE_STEPS` and
/// `SKY_STEPS`, which a test reads there).
#[cfg(test)]
const GPU: Sampling = Sampling { transmittance_steps: 40, multiple_rays: 64, multiple_steps: 20, sky_steps: 32 };
/// How far the CPU's sampling ([`CPU`]) may leave the sky's radiance and irradiance from the
/// GPU's (`GPU`), as a share of each channel.
#[cfg(test)]
const CPU_AGREES: f32 = 0.03;

/// A table over (height, direction) in 0..1 squares, sampled bilinearly.
struct Table {
    w: usize,
    h: usize,
    cells: Vec<Vec3>,
}

impl Table {
    fn build(w: usize, h: usize, mut f: impl FnMut(f32, f32) -> Vec3) -> Table {
        let mut cells = Vec::with_capacity(w * h);
        for j in 0..h {
            for i in 0..w {
                cells.push(f(i as f32 / (w - 1) as f32, j as f32 / (h - 1) as f32));
            }
        }
        Table { w, h, cells }
    }

    fn get(&self, u: f32, v: f32) -> Vec3 {
        let x = u.clamp(0.0, 1.0) * (self.w - 1) as f32;
        let y = v.clamp(0.0, 1.0) * (self.h - 1) as f32;
        let (i, j) = ((x as usize).min(self.w - 2), (y as usize).min(self.h - 2));
        let (fx, fy) = (x - i as f32, y - j as f32);
        let c = |i: usize, j: usize| self.cells[j * self.w + i];
        let (a, b, c0, d) = (c(i, j), c(i + 1, j), c(i, j + 1), c(i + 1, j + 1));
        [0, 1, 2].map(|k| {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bottom = c0[k] + (d[k] - c0[k]) * fx;
            top + (bottom - top) * fy
        })
    }
}

/// The atmosphere's tables and the sky's light derived from them, for one [`Air`] and haze.
pub(crate) struct Model {
    pub(crate) medium: Medium,
    /// Steps along a view ray of the sky (its tables' [`Sampling`]).
    sky_steps: usize,
    transmittance: Arc<Table>,
    multiple: Arc<Table>,
    sun: Vec3,
    moon: Vec3,
    sun_irradiance: Vec3,
    moon_irradiance: Vec3,
    /// What [`Lighting::outdoors`] puts in [`Sky`]: radiance up, at the horizon (across from the
    /// sun), and of the ground.
    pub(crate) zenith: Vec3,
    pub(crate) horizon: Vec3,
    pub(crate) ground: Vec3,
    /// Irradiance on level ground from the sky alone (no sun or moon disc).
    sky_irradiance: Vec3,
    /// Cached horizon-dense dome of [`Model::radiance`] sampled lazily once per model, from which
    /// order-2 SH and probe ray sky shares are pre-integrated so weather changes evaluate in
    /// microseconds instead of raymarching thousands of sky directions every frame.
    dome: OnceLock<SkyDome>,
    sh_basis: OnceLock<SkyShBasis>,
    ray_basis: OnceLock<SkyRayBasis>,
}

/// Resolution of [`SkyDome`]: azimuth slices wrapping round 2π, and horizon-dense elevation rows.
const DOME_PHI: usize = 16;
const DOME_MU: usize = 20;

/// The sky's radiance in a direction, apart from how its lights' phases (the peaks round the sun and
/// the moon) weigh it: what each light's molecules and aerosols scatter there, times its phase of
/// each; and the rest (light scattered many times, the ground's). All of it is smooth over the sky.
#[derive(Clone, Copy, Debug, Default)]
struct Scattered {
    lights: [[Vec3; 2]; 2],
    rest: Vec3,
}

/// Cached sky radiance over the sphere for one [`Model`], sampled bilinearly with wrapping azimuth
/// and horizon-concentrated elevation ([`mu_of`] / [`u_of_mu`]); its lights' phases are left out of
/// the cells and worked out in the direction asked for, so a coarse dome keeps the glow round the sun.
struct SkyDome {
    cells: Vec<Scattered>,
}

impl SkyDome {
    fn build(model: &Model) -> SkyDome {
        let mut cells = Vec::with_capacity(DOME_PHI * DOME_MU);
        for j in 0..DOME_MU {
            let y = mu_of(j as f32 / (DOME_MU - 1) as f32).clamp(-1.0, 1.0);
            let ring = (1.0 - y * y).max(0.0).sqrt();
            for i in 0..DOME_PHI {
                let phi = i as f32 / DOME_PHI as f32 * std::f32::consts::TAU;
                cells.push(model.scattered([ring * phi.cos(), y, ring * phi.sin()]));
            }
        }
        SkyDome { cells }
    }

    fn scattered(&self, d: Vec3) -> Scattered {
        let u = (d[2].atan2(d[0]) / std::f32::consts::TAU).rem_euclid(1.0) * DOME_PHI as f32;
        let i0 = (u.floor() as usize) % DOME_PHI;
        let i1 = (i0 + 1) % DOME_PHI;
        let fx = u - u.floor();
        let v = u_of_mu(d[1].clamp(-1.0, 1.0)).clamp(0.0, 1.0) * (DOME_MU - 1) as f32;
        let j0 = (v as usize).min(DOME_MU - 2);
        let fy = v - j0 as f32;
        let corners = [
            (i0, j0, (1.0 - fx) * (1.0 - fy)),
            (i1, j0, fx * (1.0 - fy)),
            (i0, j0 + 1, (1.0 - fx) * fy),
            (i1, j0 + 1, fx * fy),
        ];
        let mut out = Scattered::default();
        for (i, j, share) in corners {
            let cell = &self.cells[j * DOME_PHI + i];
            for k in 0..3 {
                for (light, from) in out.lights.iter_mut().zip(&cell.lights) {
                    light[0][k] += from[0][k] * share;
                    light[1][k] += from[1][k] * share;
                }
                out.rest[k] += cell.rest[k] * share;
            }
        }
        out
    }
}

/// Pre-integrated order-2 spherical harmonics of the five direction-dependent terms in
/// [`sky_radiance`]: `L`, `t*L`, `c*L`, `c*t*L`, and `c` (where `t = 1 - (1 - max(y, 0))^3` and
/// `c = smoothstep(0, 0.25, y)`). Any weather `zenith`/`horizon`/`coverage` combines them linearly.
struct SkyShBasis {
    l: [[f32; 4]; 9],
    tl: [[f32; 4]; 9],
    cl: [[f32; 4]; 9],
    ctl: [[f32; 4]; 9],
    c: [f32; 9],
}

/// Pre-averaged values per irradiance-probe ray ([`crate::indirect::RAYS`]) of the same five
/// direction-dependent terms over the probe Voronoi sphere.
struct SkyRayBasis {
    l: [[f32; 3]; crate::indirect::RAYS],
    tl: [[f32; 3]; crate::indirect::RAYS],
    cl: [[f32; 3]; crate::indirect::RAYS],
    ctl: [[f32; 3]; crate::indirect::RAYS],
    c: [f32; crate::indirect::RAYS],
}

/// The tables of one medium, shared by every time of day in it.
struct Tables {
    medium: Medium,
    sampling: Sampling,
    transmittance: Arc<Table>,
    multiple: Arc<Table>,
}

/// The heights of the multiple-scattering table a ground haze changes: those under 5 km or so. What
/// is above it keeps the clear air's (within `HAZY_AGREES`, tested).
const HAZY_HEIGHTS: usize = 8;

/// An air without its ground haze, and what of its tables any haze in it shares: a weather's haze
/// changes as it rises, and what the tables are worked out from hardly does.
struct Clear {
    /// (Its haze 0.)
    medium: Medium,
    sampling: Sampling,
    /// Over the transmittance table's rays: the air's optical depth...
    depth: Table,
    /// ...and what a haze of 1 at the ground adds to it.
    haze: Vec<f32>,
    /// The rays the multiple scattering is gathered over.
    rays: Vec<Vec3>,
    multiple: Arc<Table>,
}

impl Clear {
    fn new(medium: Medium, sampling: Sampling) -> Clear {
        let medium = Medium { haze: 0.0, ..medium };
        let mut haze = Vec::with_capacity(T_DIRECTIONS * T_HEIGHTS);
        let depth = Table::build(T_DIRECTIONS, T_HEIGHTS, |u, v| {
            let (depth, hazy) =
                optical_depth(&medium, GROUND_RADIUS + height_of(v), mu_of(u), sampling.transmittance_steps);
            haze.push(hazy);
            depth
        });
        let rays: Vec<Vec3> = sphere(sampling.multiple_rays).collect();
        let transmittance = Table { cells: depth.cells.iter().map(|d| d.map(|d| (-d).exp())).collect(), ..depth };
        let multiple = Table {
            w: MS_SUNS,
            h: MS_HEIGHTS,
            cells: multiple_scattering(&medium, &transmittance, 0..MS_HEIGHTS, &rays, sampling),
        };
        Clear { medium, sampling, depth, haze, rays, multiple: Arc::new(multiple) }
    }

    /// The tables with a ground haze of `haze` (`Medium::haze`).
    fn tables(&self, haze: f32) -> Tables {
        let medium = Medium { haze, ..self.medium };
        let cells = self.depth.cells.iter().zip(&self.haze).map(|(d, h)| d.map(|d| (-(d + haze * h)).exp())).collect();
        let transmittance = Table { w: T_DIRECTIONS, h: T_HEIGHTS, cells };
        let multiple = if haze > 0.0 {
            let mut cells = multiple_scattering(&medium, &transmittance, 0..HAZY_HEIGHTS, &self.rays, self.sampling);
            cells.extend_from_slice(&self.multiple.cells[HAZY_HEIGHTS * MS_SUNS..]);
            Arc::new(Table { w: MS_SUNS, h: MS_HEIGHTS, cells })
        } else {
            self.multiple.clone()
        };
        Tables { medium, sampling: self.sampling, transmittance: Arc::new(transmittance), multiple }
    }
}

/// The optical depth from radius `r` along zenith cosine `mu` to the edge of the air (the top, or the
/// ground), in `steps`, of `medium` without its haze; and what a haze of 1 at the ground adds to it.
fn optical_depth(medium: &Medium, r: f32, mu: f32, steps: usize) -> (Vec3, f32) {
    let (top, ground) = boundaries(r, mu);
    let length = ground.unwrap_or(top);
    let clear = Medium { haze: 0.0, ..*medium };
    let (mut depth, mut haze) = ([0.0f32; 3], 0.0);
    for i in 0..steps {
        let (a, b) = (i as f32 / steps as f32, (i + 1) as f32 / steps as f32);
        let t = length * (0.5 * (a + b)).powi(2);
        let dt = length * (b * b - a * a);
        let h = (r * r + t * t + 2.0 * r * mu * t).sqrt() - GROUND_RADIUS;
        let (_, _, e) = clear.at(h);
        for k in 0..3 {
            depth[k] += e[k] * dt;
        }
        haze += hazy(h) * dt;
    }
    (depth, haze)
}

fn sun_transmittance(table: &Table, r: f32, mu: f32) -> Vec3 {
    let t = table.get(u_of_mu(mu), v_of_height(r - GROUND_RADIUS));
    let seen = visible(r, mu);
    t.map(|c| c * seen)
}

/// Directions spread evenly over the sphere (a Fibonacci lattice).
fn sphere(n: usize) -> impl Iterator<Item = Vec3> {
    let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    (0..n).map(move |i| {
        let y = 1.0 - 2.0 * (i as f32 + 0.5) / n as f32;
        let ring = (1.0 - y * y).max(0.0).sqrt();
        let a = golden * i as f32;
        [a.cos() * ring, y, a.sin() * ring]
    })
}

/// Hillaire's multiple-scattering term at `heights` of its table, each under every sun of it: the
/// isotropic radiance every order past the first adds, per unit of scattering and of sunlight,
/// gathered over `rays`. A ray's steps are the same whatever the sun, so they are worked out once and
/// each sun's light looked up along them.
fn multiple_scattering(
    medium: &Medium,
    transmittance: &Table,
    heights: std::ops::Range<usize>,
    rays: &[Vec3],
    sampling: Sampling,
) -> Vec<Vec3> {
    let steps = sampling.multiple_steps;
    let suns: [(f32, f32); MS_SUNS] = std::array::from_fn(|i| {
        let mu = i as f32 / (MS_SUNS - 1) as f32 * 2.0 - 1.0;
        ((1.0 - mu * mu).max(0.0).sqrt(), mu)
    });
    let n = rays.len() as f32;
    let mut cells = Vec::with_capacity(heights.len() * MS_SUNS);
    for height in heights {
        let r = GROUND_RADIUS + height_of(height as f32 / (MS_HEIGHTS - 1) as f32);
        let mut second = [[0.0f32; 3]; MS_SUNS];
        let mut transfer = [0.0f32; 3];
        // The light of each sun at `p` (`up` its zenith) times `share`, onto what it gives at `r`.
        let mut gather = |pr: f32, up: Vec3, share: &dyn Fn(f32) -> Vec3| {
            for (second, (across, along)) in second.iter_mut().zip(suns) {
                let mu = across * up[0] + along * up[1];
                let sun = sun_transmittance(transmittance, pr, mu);
                let share = share(mu);
                for k in 0..3 {
                    second[k] += share[k] * sun[k];
                }
            }
        };
        for &w in rays {
            let (top, ground) = boundaries(r, w[1]);
            let length = ground.unwrap_or(top);
            let mut throughput = [1.0f32; 3];
            for i in 0..steps {
                let (a, b) = (i as f32 / steps as f32, (i + 1) as f32 / steps as f32);
                let t = length * (0.5 * (a + b)).powi(2);
                let dt = length * (b * b - a * a);
                let p = [w[0] * t, r + w[1] * t, w[2] * t];
                let pr = dot(p, p).sqrt();
                let (rs, ms, e) = medium.at(pr - GROUND_RADIUS);
                let mut share = [0.0f32; 3];
                for k in 0..3 {
                    let step = (-e[k] * dt).exp();
                    let integral = if e[k] > 1e-9 { (1.0 - step) / e[k] } else { dt };
                    let scattered = throughput[k] * (rs[k] + ms[k]) * integral;
                    transfer[k] += scattered;
                    share[k] = scattered / (4.0 * std::f32::consts::PI);
                    throughput[k] *= step;
                }
                gather(pr, p.map(|c| c / pr), &|_| share);
            }
            if let Some(d) = ground {
                let up = normalize_or_zero([w[0] * d, r + w[1] * d, w[2] * d]);
                let bounced = [0, 1, 2].map(|k| throughput[k] * medium.ground[k] / std::f32::consts::PI);
                gather(GROUND_RADIUS, up, &|mu| bounced.map(|c| c * mu.max(0.0)));
            }
        }
        cells.extend(second.map(|second| [0, 1, 2].map(|k| (second[k] / n) / (1.0 - (transfer[k] / n).min(0.99)))));
    }
    cells
}

impl Model {
    fn new(tables: &Tables, time: &Daytime) -> Model {
        let sun = Bearing::direction(time.sun);
        let moon = Bearing::direction(time.moon);
        let lunar = LUNAR * time.moon_light.clamp(0.0, 1.0);
        let mut model = Model {
            medium: tables.medium,
            sky_steps: tables.sampling.sky_steps,
            transmittance: tables.transmittance.clone(),
            multiple: tables.multiple.clone(),
            sun,
            moon,
            sun_irradiance: SOLAR,
            moon_irradiance: SOLAR.map(|c| c * lunar),
            zenith: [0.0; 3],
            horizon: [0.0; 3],
            ground: [0.0; 3],
            sky_irradiance: [0.0; 3],
            dome: OnceLock::new(),
            sh_basis: OnceLock::new(),
            ray_basis: OnceLock::new(),
        };
        model.zenith = model.radiance([0.0, 1.0, 0.0]);
        let across = Bearing::of(sun).azimuth + 90.0;
        let low = |azimuth: f32| model.radiance(Bearing { elevation: 3.0, azimuth }.direction());
        let (a, b) = (low(across), low(across + 180.0));
        model.horizon = [0, 1, 2].map(|k| 0.5 * (a[k] + b[k]));
        // The sky's irradiance on level ground, from a coarse cosine-weighted quadrature.
        let mut sky = [0.0f32; 3];
        let mut weight = 0.0;
        for d in sphere(64).filter(|d| d[1] > 0.0) {
            let l = model.radiance(d);
            for k in 0..3 {
                sky[k] += l[k] * d[1];
            }
            weight += d[1];
        }
        model.sky_irradiance = sky.map(|c| c / weight.max(1e-6) * std::f32::consts::PI);
        let key = model.sun_light().intensity_rgb();
        let moon_key = model.moon_light().intensity_rgb();
        let ground = [0, 1, 2].map(|k| {
            (model.sky_irradiance[k] + key[k] * sun[1].max(0.0) + moon_key[k] * moon[1].max(0.0))
                * model.medium.ground[k]
                / std::f32::consts::PI
        });
        model.ground = ground;
        model
    }

    /// Light from a body above the air at `d` with irradiance `e`, through the air down to the
    /// valley floor.
    fn through(&self, d: Vec3, e: Vec3) -> DirectionalLight {
        let r = GROUND_RADIUS + VIEW_ALTITUDE;
        let t = sun_transmittance(&self.transmittance, r, d[1]);
        let c = [0, 1, 2].map(|k| e[k] * t[k]);
        let peak = c[0].max(c[1]).max(c[2]);
        let color = if peak > 0.0 { c.map(|v| v / peak) } else { [1.0; 3] };
        DirectionalLight { direction: d, color, intensity: peak }
    }

    fn sun_light(&self) -> DirectionalLight {
        self.through(self.sun, self.sun_irradiance)
    }

    fn moon_light(&self) -> DirectionalLight {
        self.through(self.moon, self.moon_irradiance)
    }

    /// The sky's radiance seen from the valley floor in direction `d` (unit), sun and moon discs
    /// left out. Must match `sky_view` in air_luts.wgsl.
    pub(crate) fn radiance(&self, d: Vec3) -> Vec3 {
        self.seen(d, &self.scattered(d))
    }

    /// `scattered` in direction `d` under its lights' phases there, and the night's own glow.
    fn seen(&self, d: Vec3, scattered: &Scattered) -> Vec3 {
        let open = smoothstep(-0.05, 0.05, d[1]);
        let mut light = [0, 1, 2].map(|k| scattered.rest[k] + NIGHT_GLOW[k] * open);
        for (towards, [molecules, aerosols]) in [self.sun, self.moon].into_iter().zip(&scattered.lights) {
            let c = dot(d, towards);
            let (rayleigh, mie) = (phase_rayleigh(c), phase_hg(c, self.medium.g));
            for k in 0..3 {
                light[k] += rayleigh * molecules[k] + mie * aerosols[k];
            }
        }
        light
    }

    /// What the air scatters towards the valley floor from direction `d` (unit).
    fn scattered(&self, d: Vec3) -> Scattered {
        let r = GROUND_RADIUS + VIEW_ALTITUDE;
        let (top, ground) = boundaries(r, d[1]);
        let length = ground.unwrap_or(top);
        let lights = [(self.sun, self.sun_irradiance), (self.moon, self.moon_irradiance)];
        let mut out = Scattered::default();
        let mut throughput = [1.0f32; 3];
        let steps = self.sky_steps;
        for i in 0..steps {
            let (a, b) = (i as f32 / steps as f32, (i + 1) as f32 / steps as f32);
            let t = length * (0.5 * (a + b)).powi(2);
            let dt = length * (b * b - a * a);
            let p = [d[0] * t, r + d[1] * t, d[2] * t];
            let pr = dot(p, p).sqrt();
            let up = p.map(|c| c / pr);
            let (rs, ms, e) = self.medium.at(pr - GROUND_RADIUS);
            let v = v_of_height(pr - GROUND_RADIUS);
            let through = [0, 1, 2].map(|k| {
                let step = (-e[k] * dt).exp();
                let integral = if e[k] > 1e-9 { (1.0 - step) / e[k] } else { dt };
                let through = throughput[k] * integral;
                throughput[k] *= step;
                through
            });
            for ((s, irradiance), light) in lights.iter().zip(&mut out.lights) {
                let mu_s = dot(*s, up);
                let sun_t = sun_transmittance(&self.transmittance, pr, mu_s);
                let multiple = self.multiple.get(mu_s * 0.5 + 0.5, v);
                for k in 0..3 {
                    let lit = through[k] * irradiance[k];
                    light[0][k] += lit * rs[k] * sun_t[k];
                    light[1][k] += lit * ms[k] * sun_t[k];
                    out.rest[k] += lit * (rs[k] + ms[k]) * multiple[k];
                }
            }
        }
        if let Some(dist) = ground {
            let p = [d[0] * dist, r + d[1] * dist, d[2] * dist];
            let up = normalize_or_zero(p);
            for (s, irradiance) in lights {
                let sun_t = sun_transmittance(&self.transmittance, GROUND_RADIUS, dot(s, up));
                let cos = dot(s, up).max(0.0);
                for k in 0..3 {
                    out.rest[k] +=
                        throughput[k] * irradiance[k] * sun_t[k] * cos * self.medium.ground[k] / std::f32::consts::PI;
                }
            }
        }
        out
    }
}

impl DirectionalLight {
    fn intensity_rgb(&self) -> Vec3 {
        self.color.map(|c| c * self.intensity)
    }
}

/// How many airs are kept without their haze ([`Clear`]).
const AIRS: usize = 4;

/// How many models are kept (LRU, so a weather transitioning across haze levels never
/// evicts the level's own clear-sky model).
const KEPT: usize = 16;

/// Log-space buckets per e-fold for [`haze_key`] (~13% per step: ground haze affects the sky LUTs
/// only by `HAZE_SKY_SHARE` in the lowest 250 m, while aerial perspective reads exact `Fog::haze`).
const HAZE_STEPS: f32 = 8.0;

struct Cache {
    /// Each air without its haze, the last asked for at the end.
    clears: Vec<Clear>,
    models: Vec<(Air, u32, Arc<Model>)>,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache { clears: Vec::new(), models: Vec::new() });

/// The haze density as the tables are keyed by: ~13% steps, so a weather coming and going rebuilds
/// the sky tables only a few times while aerial perspective reads the exact continuous haze.
fn haze_key(haze: f32) -> u32 {
    if haze.is_finite() && haze > 1e-7 { ((haze.ln() + 20.0) * HAZE_STEPS).round() as u32 + 1 } else { 0 }
}

/// The model of `air` with a ground haze of `haze` per metre, built the first time it is asked
/// for and kept LRU for the next ones.
pub(crate) fn model(air: &Air, haze: f32) -> Arc<Model> {
    let key = haze_key(haze);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pos) = cache.models.iter().position(|(a, k, _)| a == air && *k == key) {
        let entry = cache.models.remove(pos);
        let m = entry.2.clone();
        cache.models.push(entry);
        return m;
    }
    let haze = if key == 0 { 0.0 } else { ((key - 1) as f32 / HAZE_STEPS - 20.0).exp() };
    let medium = Medium::of(&air.atmosphere, haze);
    let clear = Medium { haze: 0.0, ..medium };
    let clear = match cache.clears.iter().position(|c| c.medium == clear) {
        Some(at) => cache.clears.remove(at),
        None => Clear::new(medium, CPU),
    };
    let tables = clear.tables(medium.haze);
    if cache.clears.len() >= AIRS {
        cache.clears.remove(0);
    }
    cache.clears.push(clear);
    let model = Arc::new(Model::new(&tables, &air.time));
    if cache.models.len() >= KEPT {
        cache.models.remove(0);
    }
    cache.models.push((*air, key, model.clone()));
    model
}

/// The irradiance on level ground a clear noon gives (the sun 45° up in [`Atmosphere::CLEAR`]
/// over a light haze): what the exposure adapts towards.
fn reference_light() -> f32 {
    static REFERENCE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *REFERENCE.get_or_init(|| {
        let air =
            Air { atmosphere: Atmosphere::CLEAR, time: Daytime::sun_at(Bearing { elevation: 45.0, azimuth: 135.0 }) };
        let m = model(&air, 0.0011);
        level_light(&m)
    })
}

/// Luminance of the irradiance on level ground: sky, sun and moon.
fn level_light(m: &Model) -> f32 {
    let sun = m.sun_light();
    let moon = m.moon_light();
    luminance(m.sky_irradiance)
        + sun.intensity * luminance(sun.color) * sun.direction[1].max(0.0)
        + moon.intensity * luminance(moon.color) * moon.direction[1].max(0.0)
}

impl Lighting {
    /// Outdoors at `o.time` in `o.atmosphere`: the key light (the sun, or the moon once the sun
    /// is down), the sky drawn from the atmosphere (on `High`; its colours for `Fallback`), the
    /// ambient light, the mist and haze, and the grade with the exposure adapted to the light.
    pub fn outdoors(o: &Outdoors) -> Lighting {
        let air = Air { atmosphere: o.atmosphere, time: o.time };
        let m = model(&air, o.fog.haze);
        let sun = m.sun_light();
        let moon = m.moon_light();
        let key = if o.time.sun.elevation > MOON_KEY {
            sun
        } else {
            let rise = smoothstep(MOON_KEY, MOON_KEY - MOON_RISE, o.time.sun.elevation);
            DirectionalLight { intensity: moon.intensity * rise, ..moon }
        };
        // The exposure follows the light part of the way; the darker it is, the cooler and
        // greyer the dim light is graded ([`Grade::night`]).
        let ratio = level_light(&m).max(1e-6) / reference_light();
        let lift = (-ADAPTATION * ratio.log2()).clamp(-1.0, MOST_LIFT);
        let night = smoothstep(2.0, 7.0, -ratio.log2());
        let lamps = smoothstep(LAMPS_UNLIT, LAMPS_LIT, o.time.sun.elevation);
        let grade = Grade { exposure: o.grade.exposure + lift - LAMPLIT_DARKEN * lamps, night, ..o.grade };
        let medium = &m.medium;
        // The analytic sky's sun glow: as strong as the aerosols and haze are.
        let glow = (0.05 + 0.03 * o.atmosphere.turbidity + 40.0 * o.fog.haze).min(0.4) * luminance(medium.albedo);
        Lighting {
            sun: key,
            lights: [None; 3],
            sky: Sky {
                zenith: m.zenith,
                horizon: m.horizon,
                ground: m.ground,
                haze: glow,
                sun_disc: true,
                clouds: o.clouds,
                air: Some(air),
            },
            fog: o.fog,
            // Outdoors, as far as the settings reach.
            shadow_distance: f32::INFINITY,
            rim: 0.6,
            ambient_occlusion: 0.9,
            occlusion_radius: 0.6,
            eye_light: 0.35,
            lamps,
            grade,
            water: crate::water::WaterOptics::CLEAR,
            puddles: o.puddles,
        }
    }
}

/// The physical sky's radiance in direction `d` for the ambient light: the model's, scaled by
/// how far `sky`'s colours were moved off the model's own (by the weather), and greyed where
/// clouds cover it. `None` without an air.
pub(crate) fn sky_radiance(sky: &Sky, haze: f32, d: Vec3) -> Option<Vec3> {
    let air = sky.air.as_ref()?;
    let m = model(air, haze);
    let l = m.radiance(d);
    let scale = sky_scale(sky, &m);
    let up = d[1].clamp(0.0, 1.0);
    let t = 1.0 - (1.0 - up).powi(3);
    let clear = [0, 1, 2].map(|k| l[k] * (scale.1[k] + (scale.0[k] - scale.1[k]) * t));
    // Cloud seen from below: grey, as bright as the sky and the key light shining through it.
    let key = m.sun_light().intensity_rgb();
    let through = luminance(key) * m.sun[1].max(0.0) * CLOUD_THROUGH / std::f32::consts::PI;
    let base = luminance(clear) * 0.7 + through;
    let cover = sky.clouds.coverage.clamp(0.0, 1.0) * smoothstep(0.0, 0.25, d[1]);
    Some(clear.map(|c| c + (base - c) * cover))
}

/// Combine pre-integrated `(L, t*L, c*L, c*t*L, c)` terms linearly for `(scale, through, cover)`.
#[inline]
fn combine_sky(
    l: [f32; 3],
    tl: [f32; 3],
    cl: [f32; 3],
    ctl: [f32; 3],
    c_int: f32,
    scale: (Vec3, Vec3),
    through: f32,
    cover: f32,
) -> [f32; 3] {
    let ds = [0, 1, 2].map(|k| scale.0[k] - scale.1[k]);
    let clear = [0, 1, 2].map(|k| scale.1[k] * l[k] + ds[k] * tl[k]);
    let c_clear = [0, 1, 2].map(|k| scale.1[k] * cl[k] + ds[k] * ctl[k]);
    let c_luma = luminance(c_clear);
    [0, 1, 2].map(|k| clear[k] + cover * (0.7 * c_luma + through * c_int - c_clear[k]))
}

/// Order-2 spherical harmonics of the physical sky (`lighting::sky_harmonics`), evaluated from the
/// model's cached pre-integrated basis in microseconds instead of re-raymarching the sky each frame
/// as weather darkens or thickens the clouds. `None` without an air.
pub(crate) fn sky_harmonics(sky: &Sky, haze: f32) -> Option<[[f32; 4]; 9]> {
    let air = sky.air.as_ref()?;
    let m = model(air, haze);
    let basis = m.sh_basis();
    let scale = sky_scale(sky, &m);
    let key = m.sun_light().intensity_rgb();
    let through = luminance(key) * m.sun[1].max(0.0) * CLOUD_THROUGH / std::f32::consts::PI;
    let cover = sky.clouds.coverage.clamp(0.0, 1.0);
    let mut out = [[0.0f32; 4]; 9];
    for i in 0..9 {
        let rgb = combine_sky(
            [basis.l[i][0], basis.l[i][1], basis.l[i][2]],
            [basis.tl[i][0], basis.tl[i][1], basis.tl[i][2]],
            [basis.cl[i][0], basis.cl[i][1], basis.cl[i][2]],
            [basis.ctl[i][0], basis.ctl[i][1], basis.ctl[i][2]],
            basis.c[i],
            scale,
            through,
            cover,
        );
        out[i] = [rgb[0], rgb[1], rgb[2], 0.0];
    }
    Some(out)
}

/// Mean physical sky radiance over each irradiance-probe ray's share of the sphere
/// (`indirect::sky_shares`), evaluated from the model's cached pre-averaged basis in microseconds.
/// `None` without an air.
pub(crate) fn sky_shares(sky: &Sky, haze: f32) -> Option<[[f32; 3]; crate::indirect::RAYS]> {
    let air = sky.air.as_ref()?;
    let m = model(air, haze);
    let basis = m.ray_basis();
    let scale = sky_scale(sky, &m);
    let key = m.sun_light().intensity_rgb();
    let through = luminance(key) * m.sun[1].max(0.0) * CLOUD_THROUGH / std::f32::consts::PI;
    let cover = sky.clouds.coverage.clamp(0.0, 1.0);
    Some(std::array::from_fn(|r| {
        combine_sky(basis.l[r], basis.tl[r], basis.cl[r], basis.ctl[r], basis.c[r], scale, through, cover)
    }))
}

/// The share of the key light a cloud's base passes on downwards (for the ambient light).
const CLOUD_THROUGH: f32 = 0.08;

/// How far `sky`'s zenith and horizon were moved off the model's own: (zenith, horizon), per
/// channel; 1 when nothing changed them.
pub(crate) fn sky_scale(sky: &Sky, m: &Model) -> (Vec3, Vec3) {
    let ratio = |a: Vec3, b: Vec3| [0, 1, 2].map(|k| if b[k] > 1e-8 { (a[k] / b[k]).clamp(0.0, 4.0) } else { 1.0 });
    (ratio(sky.zenith, m.zenith), ratio(sky.horizon, m.horizon))
}

impl Model {
    /// The sun's and the moon's directions and irradiance above the air.
    pub(crate) fn bodies(&self) -> [(Vec3, Vec3); 2] {
        [(self.sun, self.sun_irradiance), (self.moon, self.moon_irradiance)]
    }

    fn dome(&self) -> &SkyDome {
        self.dome.get_or_init(|| SkyDome::build(self))
    }

    fn sh_basis(&self) -> &SkyShBasis {
        self.sh_basis.get_or_init(|| {
            use crate::lighting::{PHI, THETA};
            let dome = self.dome();
            let mut l = [[0.0f32; 3]; 9];
            let mut tl = [[0.0f32; 3]; 9];
            let mut cl = [[0.0f32; 3]; 9];
            let mut ctl = [[0.0f32; 3]; 9];
            let mut c_acc = [0.0f32; 9];
            let pi = std::f32::consts::PI;
            for i in 0..THETA {
                let theta = (i as f32 + 0.5) / THETA as f32 * pi;
                let sin_t = theta.sin();
                let cos_t = theta.cos();
                let weight = sin_t * (pi / THETA as f32) * (2.0 * pi / PHI as f32);
                let up = cos_t.clamp(0.0, 1.0);
                let t = 1.0 - (1.0 - up).powi(3);
                let cf = smoothstep(0.0, 0.25, cos_t);
                for j in 0..PHI {
                    let phi = (j as f32 + 0.5) / PHI as f32 * 2.0 * pi;
                    let d = [sin_t * phi.cos(), cos_t, sin_t * phi.sin()];
                    let rad = self.seen(d, &dome.scattered(d));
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
                    for m in 0..9 {
                        let bw = basis[m] * weight;
                        c_acc[m] += cf * bw;
                        for k in 0..3 {
                            let rk = rad[k] * bw;
                            l[m][k] += rk;
                            tl[m][k] += rk * t;
                            cl[m][k] += rk * cf;
                            ctl[m][k] += rk * (cf * t);
                        }
                    }
                }
            }
            let band = [1.0, 2.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 0.25, 0.25, 0.25, 0.25, 0.25];
            let constant = [0.282095, 0.488603, 0.488603, 0.488603, 1.092548, 1.092548, 0.315392, 1.092548, 0.546274];
            let finish = |acc: [[f32; 3]; 9]| -> [[f32; 4]; 9] {
                let mut out = [[0.0; 4]; 9];
                for i in 0..9 {
                    let s = band[i] * constant[i];
                    out[i] = [acc[i][0] * s, acc[i][1] * s, acc[i][2] * s, 0.0];
                }
                out
            };
            let mut c_out = [0.0f32; 9];
            for i in 0..9 {
                c_out[i] = c_acc[i] * band[i] * constant[i];
            }
            SkyShBasis { l: finish(l), tl: finish(tl), cl: finish(cl), ctl: finish(ctl), c: c_out }
        })
    }

    fn ray_basis(&self) -> &SkyRayBasis {
        self.ray_basis.get_or_init(|| {
            let dome = self.dome();
            let (samples, counts) = crate::indirect::sky_sample_assignments();
            let mut l = [[0.0f32; 3]; crate::indirect::RAYS];
            let mut tl = [[0.0f32; 3]; crate::indirect::RAYS];
            let mut cl = [[0.0f32; 3]; crate::indirect::RAYS];
            let mut ctl = [[0.0f32; 3]; crate::indirect::RAYS];
            let mut c_acc = [0.0f32; crate::indirect::RAYS];
            for &(d, nearest) in samples {
                let rad = self.seen(d, &dome.scattered(d));
                let up = d[1].clamp(0.0, 1.0);
                let t = 1.0 - (1.0 - up).powi(3);
                let cf = smoothstep(0.0, 0.25, d[1]);
                c_acc[nearest] += cf;
                for k in 0..3 {
                    let rk = rad[k];
                    l[nearest][k] += rk;
                    tl[nearest][k] += rk * t;
                    cl[nearest][k] += rk * cf;
                    ctl[nearest][k] += rk * (cf * t);
                }
            }
            for r in 0..crate::indirect::RAYS {
                let inv = 1.0 / counts[r].max(1) as f32;
                c_acc[r] *= inv;
                for k in 0..3 {
                    l[r][k] *= inv;
                    tl[r][k] *= inv;
                    cl[r][k] *= inv;
                    ctl[r][k] *= inv;
                }
            }
            SkyRayBasis { l, tl, cl, ctl, c: c_acc }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outdoors(elevation: f32) -> Lighting {
        Lighting::outdoors(&Outdoors {
            time: Daytime::sun_at(Bearing { elevation, azimuth: 130.0 }),
            atmosphere: Atmosphere::CLEAR,
            clouds: Clouds::NONE,
            fog: Fog { haze: 0.0011, ..Fog::NONE },
            grade: Grade::default(),
            puddles: 0.0,
        })
    }

    #[test]
    fn the_cpu_samples_the_gpus_model_more_coarsely_and_within_reach_of_it() {
        // GPU is air_luts.wgsl's sampling.
        let wgsl = include_str!("shaders/air_luts.wgsl");
        for (name, count) in [
            ("TRANSMITTANCE_STEPS", GPU.transmittance_steps),
            ("MULTIPLE_RAYS", GPU.multiple_rays),
            ("MULTIPLE_STEPS", GPU.multiple_steps),
            ("SKY_STEPS", GPU.sky_steps),
        ] {
            assert!(wgsl.contains(&format!("const {name}: i32 = {count};")), "air_luts.wgsl's {name} is not {count}");
        }
        // Coarser where it is dear, never finer.
        const {
            assert!(CPU.multiple_rays <= GPU.multiple_rays && CPU.multiple_steps <= GPU.multiple_steps);
            assert!(CPU.sky_steps <= GPU.sky_steps && CPU.transmittance_steps <= GPU.transmittance_steps);
        }
        // The light it gives is the GPU's sampling's, to within CPU_AGREES.
        for haze in [0.0005, 0.003] {
            let medium = Medium::of(&Atmosphere::CLEAR, haze);
            let (cpu, gpu) = (Clear::new(medium, CPU).tables(medium.haze), Clear::new(medium, GPU).tables(medium.haze));
            for elevation in [-8.0, -2.0, 2.0, 10.0, 30.0, 60.0] {
                let time = Daytime::sun_at(Bearing { elevation, azimuth: 130.0 });
                let (c, g) = (Model::new(&cpu, &time), Model::new(&gpu, &time));
                let pairs = [
                    ("zenith", c.zenith, g.zenith),
                    ("horizon", c.horizon, g.horizon),
                    ("ground", c.ground, g.ground),
                    ("sky irradiance", c.sky_irradiance, g.sky_irradiance),
                    ("key light", c.sun_light().intensity_rgb(), g.sun_light().intensity_rgb()),
                ];
                for (what, a, b) in pairs {
                    for k in 0..3 {
                        let off = (a[k] - b[k]).abs() / b[k].abs().max(1e-6);
                        assert!(off <= CPU_AGREES, "{what} at {elevation}° in haze {haze}: {a:?} against {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn bearings_round_trip() {
        let b = Bearing { elevation: 35.0, azimuth: 120.0 };
        let back = Bearing::of(b.direction());
        assert!((back.elevation - 35.0).abs() < 1e-3 && (back.azimuth - 120.0).abs() < 1e-3);
    }

    #[test]
    fn the_sky_is_blue_overhead_and_the_low_sun_warm() {
        let noon = outdoors(50.0);
        let z = noon.sky.zenith;
        assert!(z[2] > z[1] && z[1] > z[0], "zenith {z:?}");
        let low = outdoors(4.0);
        let (n, l) = (noon.sun.color, low.sun.color);
        assert!(l[2] / l[0] < n[2] / n[0], "low sun {l:?} not warmer than {n:?}");
        assert!(low.sun.intensity < noon.sun.intensity);
    }

    #[test]
    fn dusk_is_darker_but_exposed_up_and_cooler() {
        let noon = outdoors(50.0);
        let dusk = outdoors(-5.0);
        assert!(dusk.grade.exposure > noon.grade.exposure + 2.0);
        assert!(dusk.grade.temperature <= noon.grade.temperature);
        // The moon is the key light once the sun is down.
        assert!(dusk.sun.direction[1] > 0.0);
    }

    /// Pre-projected `sky_harmonics` and `sky_shares` match brute-force integration over clear,
    /// overcast and storm-darkened skies, and stay fast while weather changes every frame.
    #[test]
    fn preprojected_sky_harmonics_and_probe_shares_match_direct_integration() {
        for (elevation, coverage, dark) in [(45.0, 0.0, 0.0), (45.0, 0.9, 0.7), (5.0, 0.5, 0.3), (-5.0, 0.8, 0.8)] {
            let mut l = outdoors(elevation);
            l.sky.clouds.coverage = coverage;
            let scale = 1.0 - 0.72 * dark;
            l.sky.zenith = l.sky.zenith.map(|c| c * scale);
            l.sky.horizon = l.sky.horizon.map(|c| c * scale);
            let fast_sh = sky_harmonics(&l.sky, l.fog.haze).expect("physical sky");
            let direct_sh = crate::lighting::project_sky(|d, _, _| sky_radiance(&l.sky, l.fog.haze, d).unwrap());
            let sh_peak = direct_sh.iter().flatten().fold(1e-4f32, |m, v| m.max(v.abs()));
            for i in 0..9 {
                for k in 0..3 {
                    let err = (fast_sh[i][k] - direct_sh[i][k]).abs() / sh_peak;
                    assert!(
                        err < 0.015,
                        "SH[{i}][{k}] at {elevation}° cover {coverage} dark {dark}: fast {} vs direct {} (err {err})",
                        fast_sh[i][k],
                        direct_sh[i][k]
                    );
                }
            }
            let fast_rays = sky_shares(&l.sky, l.fog.haze).expect("physical sky");
            let (samples, counts) = crate::indirect::sky_sample_assignments();
            let mut direct_rays = [[0.0f32; 3]; crate::indirect::RAYS];
            for &(d, nearest) in samples {
                let rad = sky_radiance(&l.sky, l.fog.haze, d).unwrap();
                for k in 0..3 {
                    direct_rays[nearest][k] += rad[k];
                }
            }
            for r in 0..crate::indirect::RAYS {
                for k in 0..3 {
                    direct_rays[r][k] /= counts[r].max(1) as f32;
                }
            }
            let ray_peak = direct_rays.iter().flatten().fold(1e-4f32, |m, v| m.max(v.abs()));
            for r in 0..crate::indirect::RAYS {
                for k in 0..3 {
                    let err = (fast_rays[r][k] - direct_rays[r][k]).abs() / ray_peak;
                    assert!(
                        err < 0.03,
                        "ray[{r}][{k}] at {elevation}° cover {coverage} dark {dark}: fast {} vs direct {} (err {err})",
                        fast_rays[r][k],
                        direct_rays[r][k]
                    );
                }
            }
        }
    }

    /// Stepping ground haze across a weather transition never evicts the level's base haze model
    /// from the LRU cache when both are queried each frame.
    #[test]
    fn weather_haze_transition_does_not_evict_base_biome_model() {
        let air =
            Air { atmosphere: Atmosphere::CLEAR, time: Daytime::sun_at(Bearing { elevation: 42.0, azimuth: 135.0 }) };
        let base_haze = 0.0011;
        let base = model(&air, base_haze);
        for step in 1..=25 {
            let weather_haze = base_haze + (step as f32 / 25.0) * 0.025;
            // Base lighting queried first (App::lighting), then weather lighting (Renderer::prepare).
            let again = model(&air, base_haze);
            assert!(Arc::ptr_eq(&base, &again), "step {step}: base biome model stayed resident in LRU");
            let _ = model(&air, weather_haze);
        }
    }

    /// How far what a haze shares with the clear air ([`Clear::tables`]: the multiple scattering high
    /// up) may leave the sky from one worked out whole, as a share of each channel.
    const HAZY_AGREES: f32 = 0.02;

    /// A hazy air's tables taken from the clear air's give the sky one worked out whole gives, from a
    /// fair day's haze to the thickest fog a weather brings.
    #[test]
    fn a_haze_shares_the_clear_airs_tables() {
        for haze in [0.0004f32, 0.0036, 0.0285] {
            let medium = Medium::of(&Atmosphere::CLEAR, haze);
            let clear = Clear::new(medium, CPU);
            let shared = clear.tables(medium.haze);
            let cells = multiple_scattering(&medium, &shared.transmittance, 0..MS_HEIGHTS, &clear.rays, CPU);
            let whole = Tables {
                multiple: Arc::new(Table { w: MS_SUNS, h: MS_HEIGHTS, cells }),
                transmittance: shared.transmittance.clone(),
                ..shared
            };
            for elevation in [-4.0, 8.0, 60.0] {
                let time = Daytime::sun_at(Bearing { elevation, azimuth: 135.0 });
                let (a, b) = (Model::new(&clear.tables(medium.haze), &time), Model::new(&whole, &time));
                for (what, a, b) in [
                    ("zenith", a.zenith, b.zenith),
                    ("horizon", a.horizon, b.horizon),
                    ("sky irradiance", a.sky_irradiance, b.sky_irradiance),
                ] {
                    for k in 0..3 {
                        let off = (a[k] - b[k]).abs() / b[k].abs().max(1e-6);
                        assert!(
                            off <= HAZY_AGREES,
                            "{what} at {elevation}° in haze {haze}: {a:?} against {b:?} ({off})"
                        );
                    }
                }
            }
        }
    }

    /// What a weather's rise costs the CPU a step of its haze: the first has an air's tables to work out,
    /// each after it takes most of them from there.
    #[test]
    #[ignore = "times the CPU: run by hand"]
    fn a_haze_step_timed() {
        use std::time::Instant;
        let air =
            Air { atmosphere: Atmosphere::CLEAR, time: Daytime::sun_at(Bearing { elevation: 41.0, azimuth: 135.0 }) };
        for step in 0..8 {
            let begun = Instant::now();
            let m = model(&air, 0.0011 * 1.2f32.powi(step));
            let tables = begun.elapsed();
            m.sh_basis();
            m.ray_basis();
            println!("step {step}: {:?}, {tables:?} of it the tables", begun.elapsed());
        }
    }
}
