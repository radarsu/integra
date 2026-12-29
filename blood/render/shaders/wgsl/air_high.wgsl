// `High`'s side of the atmosphere: the tables air_luts.wgsl computes, read by every scene shader
// (light/air.blood binds them). The sky is the sky view table plus the sun's and moon's discs; the air in
// front of a surface is the aerial perspective table (molecules, aerosols, far haze), then the
// volumetric light (near mist and haze in light shafts), else the mist analytically, lit as the
// volume lights it.

@group(0) @binding(9) var air_sampler: sampler;
// Layer 0: the transmittance table; from `ENVIRONMENT_LAYER` on, the sky's environment map, each
// layer prefiltered for a rougher surface (light/environment.blood).
@group(0) @binding(10) var sky_maps: texture_2d_array<f32>;
@group(0) @binding(11) var sky_view_map: texture_2d<f32>;
@group(0) @binding(12) var aerial_map: texture_3d<f32>;
@group(0) @binding(13) var volume_map: texture_3d<f32>;

// The sun disc as drawn (larger than the real one, so it reads), and how bright, as for the
// gradient sky; the moon's disc.
const SUN_DRAWN: f32 = 0.0105;
const DISC_GAIN: f32 = 60.0;
const MOON_DRAWN: f32 = 0.012;
// How far forward mist scatters (Henyey-Greenstein g). Must match air_luts.wgsl.
const MIST_FORWARD: f32 = 0.6;

fn air_transmittance(r: f32, mu: f32) -> vec3<f32> {
    return textureSampleLevel(sky_maps, air_sampler, transmittance_uv(r, mu), 0, 0.0).rgb * air_visible(r, mu);
}

// How far the weather moved the sky off the model's own, looking `y` up.
fn air_sky_scale(y: f32) -> vec3<f32> {
    let up = clamp(y, 0.0, 1.0);
    let t = 1.0 - pow(1.0 - up, 3.0);
    return mix(scene.sky_horizon.rgb, scene.sky_zenith.rgb, t);
}

// Azimuth wraps at +X. Longitude at the poles is arbitrary.
fn panorama_uv(d: vec3<f32>) -> vec2<f32> {
    var u = 0.0;
    if (d.x != 0.0 || d.z != 0.0) {
        u = atan2(d.z, d.x) / (2.0 * PI);
    }
    return vec2<f32>(u, acos(clamp(d.y, -1.0, 1.0)) / PI);
}

fn panorama_sky(d: vec3<f32>) -> vec3<f32> {
    return textureSampleLevel(sky_view_map, air_sampler, panorama_uv(d), 0.0).rgb;
}

const ENVIRONMENT_LAYER: i32 = 1;

// What a surface as rough as `roughness` reflects of the sky along `r`: the environment map between
// the two layers prefiltered for the nearest roughnesses (evenly spaced, 0 to 1).
fn environment_light(r: vec3<f32>, roughness: f32) -> vec3<f32> {
    let level = clamp(roughness, 0.0, 1.0) * (scene.detail.y - 1.0);
    let under = min(i32(level), i32(scene.detail.y) - 2);
    let uv = panorama_uv(r);
    let a = textureSampleLevel(sky_maps, air_sampler, uv, ENVIRONMENT_LAYER + under, 0.0).rgb;
    let b = textureSampleLevel(sky_maps, air_sampler, uv, ENVIRONMENT_LAYER + under + 1, 0.0).rgb;
    let kept = mix(a, b, level - f32(under));
    // The flash of this frame: the map is made without one (environment.wgsl). A panorama takes none.
    return select(kept, kept + sky_flash(r), scene.air.x >= 0.0);
}

fn air_sky(d: vec3<f32>, disc: bool) -> vec3<f32> {
    let r = air_eye_radius();
    var c = textureSampleLevel(sky_view_map, air_sampler, sky_view_uv(d, r), 0.0).rgb * air_sky_scale(d.y);
    // Fade the sun/moon discs smoothly behind thickening clouds rather than snapping off.
    let disc_fade = 1.0 - smoothstep(0.65, 0.94, scene.clouds.x);
    if (disc && scene.sun_air.w > 0.5 && disc_fade > 0.0) {
        let through = air_transmittance(r, d.y) * scene.solar.w;
        let sun_edge = cos(SUN_DRAWN);
        let sun = smoothstep(sun_edge - 0.00004, sun_edge + 0.00002, dot(d, scene.sun_air.xyz));
        let moon_edge = cos(MOON_DRAWN);
        let moon = smoothstep(moon_edge - 0.00004, moon_edge + 0.00002, dot(d, scene.moon_air.xyz));
        c = c + (scene.solar.rgb * sun + scene.lunar.rgb * moon) * through * (DISC_GAIN * disc_fade);
    }
    return c;
}

// The sun's (a: 1) or the moon's (a: 0) light at `altitude` (world Y), whichever is brighter,
// dimmed as the weather dims the key light.
fn air_cloud_light(altitude: f32) -> vec4<f32> {
    let r = AIR_GROUND + max(altitude * 0.001, 0.0);
    let sun = scene.solar.rgb * air_transmittance(r, scene.sun_air.y) * scene.solar.w;
    let moon = scene.lunar.rgb * air_transmittance(r, scene.moon_air.y) * scene.solar.w;
    let weight = vec3<f32>(0.2126, 0.7152, 0.0722);
    if (dot(sun, weight) >= dot(moon, weight)) {
        return vec4<f32>(sun, 1.0);
    }
    return vec4<f32>(moon, 0.0);
}

// A frustum table's coordinate for screen `uv` and distance `along` (in the table's own
// measure) out of `reach`, and how much of the first slice it is in (0 at the eye).
fn frustum_sample(map: texture_3d<f32>, uv: vec2<f32>, along: f32, reach: f32) -> vec4<f32> {
    let size = vec3<f32>(textureDimensions(map));
    let s = aerial_slice(along, reach) * size.z;
    let half = 0.5 / size.xy;
    let at = vec3<f32>(clamp(uv, half, vec2<f32>(1.0) - half), (max(s, 1.0) - 0.5) / size.z);
    let v = textureSampleLevel(map, air_sampler, at, 0.0);
    return mix(vec4<f32>(0.0, 0.0, 0.0, 1.0), v, clamp(s, 0.0, 1.0));
}

// The light a thick mist scatters towards the eye looking along `d`: the key light (unshadowed:
// what is beyond the volume) and the sky. Must match the volume's lighting in air_luts.wgsl.
fn mist_light(d: vec3<f32>) -> vec3<f32> {
    let phase = 1.0 / (4.0 * PI) + scene.fog.w * phase_hg(dot(d, scene.sun_dir.xyz), MIST_FORWARD);
    let ambient = 0.5 * (sh_irradiance(vec3<f32>(0.0, 1.0, 0.0)) + sh_irradiance(vec3<f32>(0.0, -1.0, 0.0)));
    return scene.sun_color.rgb * phase + ambient;
}

fn air_fog(color: vec3<f32>, world: vec3<f32>, to: vec3<f32>, dist: f32) -> Fog {
    let d = to / max(dist, 1e-4);
    let clip = view.view_proj * vec4<f32>(world, 1.0);
    let ndc = clip.xy / max(clip.w, 1e-4);
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    // The air: molecules, aerosols and the far haze.
    let ap = frustum_sample(aerial_map, uv, dist, scene.air.w);
    var fog = Fog(color * ap.a + ap.rgb * scene.sky_horizon.rgb, ap.a);
    // The mist (and, in the volume, the near haze).
    let mist = scene.fog.x;
    let reach = scene.air.y;
    if (reach > 0.0) {
        let depth = max(-(view.view * vec4<f32>(world, 1.0)).z, 0.0);
        if (depth > reach && mist > 0.0) {
            // Past the volume's end, analytically.
            let ends = reach * dist / max(depth, 1e-4);
            let to_end = d * ends;
            let beyond = optical_depth(to, dist, mist, scene.fog.y, scene.fog.z)
                - optical_depth(to_end, length(to_end), mist, scene.fog.y, scene.fog.z);
            fog = fog_mix(fog, mist_light(d), 1.0 - exp(-max(beyond, 0.0)));
        }
        let v = frustum_sample(volume_map, uv, depth, reach);
        fog = Fog(fog.color * v.a + v.rgb, fog.transmittance * v.a);
    } else if (mist > 0.0) {
        let mist_depth = optical_depth(to, dist, mist, scene.fog.y, scene.fog.z);
        fog = fog_mix(fog, mist_light(d), 1.0 - exp(-mist_depth));
    }
    return fog;
}

// The sky seen through the volumetric light in direction `d`: shafts against the sky.
fn air_through_sky(color: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    if (scene.air.y <= 0.0) {
        return color;
    }
    let clip = view.view_proj * vec4<f32>(d, 0.0);
    let ndc = clip.xy / max(clip.w, 1e-4);
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let v = frustum_sample(volume_map, uv, scene.air.y, scene.air.y);
    return color * v.a + v.rgb;
}
