// The atmosphere's physical model (light/atmosphere.blood, which holds its constants' meaning and
// computes the same model on the CPU for the key light, the ambient light and `Fallback`'s
// colours): air molecules (Rayleigh), aerosols (Mie), ozone, and a dense ground haze low down,
// with the coefficients in `scene` (per km at the bottom of each layer). Heights and distances
// are km from the planet's centre (`r`) or above its ground (`h`); world Y 0 is the ground.
// The lookup tables' axes are shared by the passes that write them (air_luts.wgsl) and those
// that read them (air_high.wgsl).

const AIR_GROUND: f32 = 6360.0;
const AIR_TOP: f32 = 6460.0;
const AIR_RAYLEIGH_HEIGHT: f32 = 8.0;
const AIR_MIE_HEIGHT: f32 = 1.2;
const AIR_HAZE_HEIGHT: f32 = 0.25;
const AIR_OZONE_CENTRE: f32 = 25.0;
// How much of the ground haze the sky and the sunlight go through (`HAZE_SKY_SHARE` in
// light/atmosphere.blood): what the tables pass to `air_medium`; the aerial perspective takes all of it.
const HAZE_SKY_SHARE: f32 = 0.2;
const AIR_OZONE_WIDTH: f32 = 15.0;
// The sun's angular radius, radians.
const AIR_DISC: f32 = 0.0047;
// The tables' sizes (light/air.blood).
const TRANSMITTANCE_SIZE: vec2<f32> = vec2<f32>(256.0, 128.0);
const MULTIPLE_SIZE: vec2<f32> = vec2<f32>(32.0, 32.0);

struct AirMedium {
    rayleigh: vec3<f32>,
    // Aerosols' and haze's scattering.
    aerosol: vec3<f32>,
    extinction: vec3<f32>,
};

// The medium at altitude `h` (km); `haze` scales the ground haze (0 leaves it out).
fn air_medium(h_in: f32, haze: f32) -> AirMedium {
    let h = max(h_in, 0.0);
    let r = exp(-h / AIR_RAYLEIGH_HEIGHT);
    let m = exp(-h / AIR_MIE_HEIGHT);
    let z = exp(-h / AIR_HAZE_HEIGHT) * haze;
    let o = max(1.0 - abs(h - AIR_OZONE_CENTRE) / AIR_OZONE_WIDTH, 0.0);
    var out: AirMedium;
    out.rayleigh = scene.rayleigh.rgb * r;
    out.aerosol = scene.mie.rgb * m + scene.ozone.w * scene.aerosol.rgb * z;
    out.extinction = out.rayleigh + vec3<f32>(scene.mie.w * m + scene.ozone.w * z) + scene.ozone.rgb * o;
    return out;
}

// Distance from radius `r` along zenith cosine `mu` to the top of the air.
fn air_to_top(r: f32, mu: f32) -> f32 {
    let disc = r * r * (mu * mu - 1.0) + AIR_TOP * AIR_TOP;
    return max(-r * mu + sqrt(max(disc, 0.0)), 0.0);
}

// Distance to the ground, or -1 when the ray misses it.
fn air_to_ground(r: f32, mu: f32) -> f32 {
    let disc = r * r * (mu * mu - 1.0) + AIR_GROUND * AIR_GROUND;
    if (mu >= 0.0 || disc < 0.0) {
        return -1.0;
    }
    return max(-r * mu - sqrt(disc), 0.0);
}

// How much of the sun's disc stands above the horizon from radius `r` at zenith cosine `mu`.
fn air_visible(r: f32, mu: f32) -> f32 {
    let horizon = -sqrt(max(1.0 - (AIR_GROUND / r) * (AIR_GROUND / r), 0.0));
    return smoothstep(-AIR_DISC, AIR_DISC, mu - horizon);
}

fn phase_rayleigh(c: f32) -> f32 {
    return 3.0 / (16.0 * PI) * (1.0 + c * c);
}

// The tables' height axis, 0..1 to km above the ground. Must match `height_of` in light/atmosphere.blood.
fn air_height(v: f32) -> f32 {
    let v2 = v * v;
    return (AIR_TOP - AIR_GROUND) * v2 * v2;
}

fn air_v(h: f32) -> f32 {
    return sqrt(sqrt(clamp(h / (AIR_TOP - AIR_GROUND), 0.0, 1.0)));
}

// The transmittance table's direction axis, 0..1 to the zenith cosine. Must match `mu_of`.
fn air_mu(u: f32) -> f32 {
    let x = 2.0 * u - 1.0;
    return x * abs(x);
}

fn air_u(mu: f32) -> f32 {
    return 0.5 + 0.5 * sign(mu) * sqrt(abs(mu));
}

// A table's 0..1 axes (first texel at 0, last at 1) to texture coordinates.
fn lut_uv(x: vec2<f32>, size: vec2<f32>) -> vec2<f32> {
    return (clamp(x, vec2<f32>(0.0), vec2<f32>(1.0)) * (size - 1.0) + 0.5) / size;
}

fn transmittance_uv(r: f32, mu: f32) -> vec2<f32> {
    return lut_uv(vec2<f32>(air_u(mu), air_v(r - AIR_GROUND)), TRANSMITTANCE_SIZE);
}

fn multiple_uv(r: f32, mu_s: f32) -> vec2<f32> {
    return lut_uv(vec2<f32>(mu_s * 0.5 + 0.5, air_v(r - AIR_GROUND)), MULTIPLE_SIZE);
}

// The sky view table: x the azimuth (wrapping), y the zenith angle, dense at the horizon as
// seen from radius `r` (Hillaire's mapping).
fn sky_view_uv(d: vec3<f32>, r: f32) -> vec2<f32> {
    let horizon = sqrt(max(r * r - AIR_GROUND * AIR_GROUND, 0.0)) / r;
    let beta = acos(clamp(horizon, -1.0, 1.0));
    let zenith_horizon = PI - beta;
    let zenith = acos(clamp(d.y, -1.0, 1.0));
    var v: f32;
    if (zenith < zenith_horizon) {
        v = (1.0 - sqrt(max(1.0 - zenith / zenith_horizon, 0.0))) * 0.5;
    } else {
        v = sqrt(max((zenith - zenith_horizon) / max(beta, 1e-5), 0.0)) * 0.5 + 0.5;
    }
    let azimuth = atan2(d.x, -d.z) / (2.0 * PI);
    return vec2<f32>(fract(azimuth + 1.0), v);
}

fn sky_view_direction(uv: vec2<f32>, r: f32) -> vec3<f32> {
    let horizon = sqrt(max(r * r - AIR_GROUND * AIR_GROUND, 0.0)) / r;
    let beta = acos(clamp(horizon, -1.0, 1.0));
    let zenith_horizon = PI - beta;
    var zenith: f32;
    if (uv.y < 0.5) {
        let c = 1.0 - 2.0 * uv.y;
        zenith = (1.0 - c * c) * zenith_horizon;
    } else {
        let c = uv.y * 2.0 - 1.0;
        zenith = zenith_horizon + c * c * beta;
    }
    let azimuth = uv.x * 2.0 * PI;
    let s = sin(zenith);
    return vec3<f32>(sin(azimuth) * s, cos(zenith), -cos(azimuth) * s);
}

// The eye's radius, km.
fn air_eye_radius() -> f32 {
    return AIR_GROUND + max(view.eye.y * 0.001, 0.001);
}

// The aerial perspective's slices: slice `k` (of `n`) ends at reach · ((k + 1) / n)², and a
// distance's coordinate along them.
fn aerial_slice(distance: f32, reach: f32) -> f32 {
    return sqrt(clamp(distance / reach, 0.0, 1.0));
}
