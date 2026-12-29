// The atmosphere's lookup tables and the volumetric light, computed on `High` (light/air.blood says when
// each is redone and how big it is):
//
// - transmittance: from any height, along any direction, to the edge of the air;
// - multiple scattering: Hillaire's isotropic term for every order past the first;
// - sky view: the sky's radiance seen from the eye, every direction, sun and moon;
// - aerial perspective: over the camera's frustum, what the air (molecules, aerosols, and the
//   ground haze beyond where the volumetric light takes it over) scatters in towards the eye
//   and how much it lets through, out to the camera's far plane;
// - volume: over the near frustum, the mist and haze lit by the key light through the shadow
//   map (shafts between trees and buildings), by the sky, and by the local lights (halos round
//   lamps), integrated front to back; with the fog effects bring (data/vfx.blood `FogBlob`) in it.
//
// Every frustum table is a grid of columns: one thread marches a column front to back and
// writes each slice as the light gathered and the share let through up to its far end.

@group(1) @binding(0) var lut_sampler: sampler;
@group(1) @binding(1) var transmittance_in: texture_2d<f32>;
@group(1) @binding(2) var multiple_in: texture_2d<f32>;
@group(1) @binding(3) var out_2d: texture_storage_2d<rgba16float, write>;
@group(1) @binding(4) var out_3d: texture_storage_3d<rgba16float, write>;

// Fog effects bring (light/air.blood, data/vfx.blood `FogBlob`): balls of it, the nearest first.
struct AirFogBlob {
    // xyz: centre; w: radius
    centre: vec4<f32>,
    // rgb: albedo; a: extinction a metre at its heart
    albedo: vec4<f32>,
    // rgb: light given off a metre at its heart; a: how billowed (0..1)
    emission: vec4<f32>,
};

struct AirFog {
    // x: how many
    count: vec4<u32>,
    blobs: array<AirFogBlob, 32>,
};

@group(1) @binding(5) var<uniform> air_fog: AirFog;

// The most fog blobs one column of the volume passes through.
const COLUMN_FOG: u32 = 8u;

// How finely the GPU integrates the model: `GPU_SAMPLING` of light/air_tests.blood, which
// checks it here and holds the CPU's coarser sampling to it.
const TRANSMITTANCE_STEPS: i32 = 40;
const MULTIPLE_RAYS: i32 = 64;
const MULTIPLE_STEPS: i32 = 20;
const SKY_STEPS: i32 = 32;
// Samples per aerial perspective slice.
const AERIAL_STEPS: i32 = 2;
// How far forward mist scatters (Henyey-Greenstein g).
const MIST_G: f32 = 0.6;

fn lut_transmittance(r: f32, mu: f32) -> vec3<f32> {
    return textureSampleLevel(transmittance_in, lut_sampler, transmittance_uv(r, mu), 0.0).rgb * air_visible(r, mu);
}

fn lut_multiple(r: f32, mu_s: f32) -> vec3<f32> {
    return textureSampleLevel(multiple_in, lut_sampler, multiple_uv(r, mu_s), 0.0).rgb;
}

// Transmittance from radius `r` along zenith cosine `mu` to the edge of the air (top or ground).
fn air_optical(r: f32, mu: f32) -> vec3<f32> {
    let ground = air_to_ground(r, mu);
    let span = select(air_to_top(r, mu), ground, ground >= 0.0);
    var depth = vec3<f32>(0.0);
    let n = f32(TRANSMITTANCE_STEPS);
    for (var i = 0; i < TRANSMITTANCE_STEPS; i = i + 1) {
        let a = f32(i) / n;
        let b = f32(i + 1) / n;
        let t = span * (0.25 * (a + b) * (a + b));
        let dt = span * (b * b - a * a);
        let h = sqrt(r * r + t * t + 2.0 * r * mu * t) - AIR_GROUND;
        depth = depth + air_medium(h, HAZE_SKY_SHARE).extinction * dt;
    }
    return exp(-depth);
}

@compute @workgroup_size(8, 8, 1)
fn air_transmittance_lut(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_2d);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let x = vec2<f32>(id.xy) / vec2<f32>(size - vec2<u32>(1u));
    let r = AIR_GROUND + air_height(x.y);
    textureStore(out_2d, id.xy, vec4<f32>(air_optical(r, air_mu(x.x)), 1.0));
}

// Hillaire's multiple scattering: from radius `r` under a sun at zenith cosine `mu_s`, the
// second order gathered over the sphere, and the share of light the air passes on per order.
@compute @workgroup_size(8, 8, 1)
fn air_multiple_lut(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_2d);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let x = vec2<f32>(id.xy) / vec2<f32>(size - vec2<u32>(1u));
    let mu_s = x.x * 2.0 - 1.0;
    let r = AIR_GROUND + air_height(x.y);
    let sun = vec3<f32>(sqrt(max(1.0 - mu_s * mu_s, 0.0)), mu_s, 0.0);
    var second = vec3<f32>(0.0);
    var transfer = vec3<f32>(0.0);
    let golden = PI * (3.0 - sqrt(5.0));
    let n = f32(MULTIPLE_STEPS);
    for (var w = 0; w < MULTIPLE_RAYS; w = w + 1) {
        let y = 1.0 - 2.0 * (f32(w) + 0.5) / f32(MULTIPLE_RAYS);
        let ring = sqrt(max(1.0 - y * y, 0.0));
        let a = golden * f32(w);
        let d = vec3<f32>(cos(a) * ring, y, sin(a) * ring);
        let ground = air_to_ground(r, d.y);
        let span = select(air_to_top(r, d.y), ground, ground >= 0.0);
        var throughput = vec3<f32>(1.0);
        for (var i = 0; i < MULTIPLE_STEPS; i = i + 1) {
            let a0 = f32(i) / n;
            let b0 = f32(i + 1) / n;
            let t = span * (0.25 * (a0 + b0) * (a0 + b0));
            let dt = span * (b0 * b0 - a0 * a0);
            let p = vec3<f32>(d.x * t, r + d.y * t, d.z * t);
            let pr = length(p);
            let m = air_medium(pr - AIR_GROUND, HAZE_SKY_SHARE);
            let sun_t = lut_transmittance(pr, dot(sun, p / pr));
            let scatter = m.rayleigh + m.aerosol;
            let step = exp(-m.extinction * dt);
            let integral = select(vec3<f32>(dt), (1.0 - step) / max(m.extinction, vec3<f32>(1e-9)), m.extinction > vec3<f32>(1e-9));
            second = second + throughput * scatter * sun_t / (4.0 * PI) * integral;
            transfer = transfer + throughput * scatter * integral;
            throughput = throughput * step;
        }
        if (ground >= 0.0) {
            let p = vec3<f32>(d.x * ground, r + d.y * ground, d.z * ground);
            let up = normalize(p);
            let cos_s = dot(sun, up);
            second = second + throughput * lut_transmittance(AIR_GROUND, cos_s) * max(cos_s, 0.0) * scene.albedo.rgb / PI;
        }
    }
    let count = f32(MULTIPLE_RAYS);
    let out = (second / count) / (1.0 - min(transfer / count, vec3<f32>(0.99)));
    textureStore(out_2d, id.xy, vec4<f32>(out, 1.0));
}

// The light a sample of `m` at radius `pr` (unit position `up`) scatters along a ray in
// direction `d`, from the sun and the moon, per unit length.
fn air_source(m: AirMedium, pr: f32, up: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    var source = vec3<f32>(0.0);
    for (var b = 0; b < 2; b = b + 1) {
        let body = select(scene.moon_air.xyz, scene.sun_air.xyz, b == 0);
        let irradiance = select(scene.lunar.rgb, scene.solar.rgb, b == 0);
        let c = dot(d, body);
        let mu_s = dot(body, up);
        let sun_t = lut_transmittance(pr, mu_s);
        let multiple = lut_multiple(pr, mu_s);
        source = source + irradiance * (m.rayleigh * (phase_rayleigh(c) * sun_t + multiple)
            + m.aerosol * (phase_hg(c, scene.rayleigh.w) * sun_t + multiple));
    }
    return source;
}

// The sky seen from the eye in every direction. Must match `AirTables.radiance` in light/atmosphere.blood.
@compute @workgroup_size(8, 8, 1)
fn air_sky_view_lut(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_2d);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let r = air_eye_radius();
    let d = sky_view_direction((vec2<f32>(id.xy) + 0.5) / vec2<f32>(size), r);
    let ground = air_to_ground(r, d.y);
    let span = select(air_to_top(r, d.y), ground, ground >= 0.0);
    var light = vec3<f32>(0.0);
    var throughput = vec3<f32>(1.0);
    let n = f32(SKY_STEPS);
    for (var i = 0; i < SKY_STEPS; i = i + 1) {
        let a = f32(i) / n;
        let b = f32(i + 1) / n;
        let t = span * (0.25 * (a + b) * (a + b));
        let dt = span * (b * b - a * a);
        let p = vec3<f32>(d.x * t, r + d.y * t, d.z * t);
        let pr = length(p);
        let m = air_medium(pr - AIR_GROUND, HAZE_SKY_SHARE);
        let source = air_source(m, pr, p / pr, d);
        let step = exp(-m.extinction * dt);
        let integral = select(vec3<f32>(dt), (1.0 - step) / max(m.extinction, vec3<f32>(1e-9)), m.extinction > vec3<f32>(1e-9));
        light = light + throughput * source * integral;
        throughput = throughput * step;
    }
    if (ground >= 0.0) {
        let p = vec3<f32>(d.x * ground, r + d.y * ground, d.z * ground);
        let up = normalize(p);
        for (var b = 0; b < 2; b = b + 1) {
            let body = select(scene.moon_air.xyz, scene.sun_air.xyz, b == 0);
            let irradiance = select(scene.lunar.rgb, scene.solar.rgb, b == 0);
            let cos_s = dot(body, up);
            light = light + throughput * irradiance * lut_transmittance(AIR_GROUND, cos_s) * max(cos_s, 0.0) * scene.albedo.rgb / PI;
        }
    }
    let open = smoothstep(-0.05, 0.05, d.y);
    textureStore(out_2d, id.xy, vec4<f32>(light + scene.night.rgb * open, 1.0));
}

// The world direction through the centre of column `id` of a frustum grid `size` across.
fn column_ray(id: vec2<u32>, size: vec2<u32>) -> vec3<f32> {
    let uv = (vec2<f32>(id) + 0.5) / vec2<f32>(size);
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    // Reversed depth: the far plane at 0, the near plane at 1.
    let far = view.inv_view_proj * vec4<f32>(ndc, 0.0, 1.0);
    let near = view.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    return normalize(far.xyz / far.w - near.xyz / near.w);
}

// What the air scatters towards the eye along the camera's frustum, slice by slice out to
// `scene.air.w`: molecules and aerosols everywhere, the ground haze from `scene.air.z` on (nearer
// than that the volume holds it). Flat ground: at these distances the planet's curve is nothing.
@compute @workgroup_size(8, 8, 1)
fn air_aerial_lut(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_3d);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let d = column_ray(id.xy, size.xy);
    let eye = view.eye.xyz;
    let reach = scene.air.w;
    let start = scene.air.z;
    var light = vec3<f32>(0.0);
    var throughput = vec3<f32>(1.0);
    let slices = f32(size.z);
    for (var k = 0u; k < size.z; k = k + 1u) {
        let t0 = reach * (f32(k) / slices) * (f32(k) / slices);
        let t1 = reach * (f32(k + 1u) / slices) * (f32(k + 1u) / slices);
        for (var s = 0; s < AERIAL_STEPS; s = s + 1) {
            let t = mix(t0, t1, (f32(s) + 0.5) / f32(AERIAL_STEPS));
            let dt = (t1 - t0) / f32(AERIAL_STEPS) * 0.001;
            let p = eye + d * t;
            let h = max(p.y, 0.0) * 0.001;
            let pr = AIR_GROUND + h;
            let m = air_medium(h, smoothstep(start * 0.9, start * 1.1 + 1.0, t));
            let source = air_source(m, pr, vec3<f32>(0.0, 1.0, 0.0), d);
            let step = exp(-m.extinction * dt);
            let integral = select(vec3<f32>(dt), (1.0 - step) / max(m.extinction, vec3<f32>(1e-9)), m.extinction > vec3<f32>(1e-9));
            light = light + throughput * source * integral;
            throughput = throughput * step;
        }
        let kept = dot(throughput, vec3<f32>(1.0 / 3.0));
        textureStore(out_3d, vec3<u32>(id.xy, k), vec4<f32>(light, kept));
    }
}

// The key light's shadow at `world`, `depth` from the camera: one comparison tap of the cascade
// it falls in (the volume's samples average many).
fn volume_shadow(world: vec3<f32>, depth: f32) -> f32 {
    if (scene.sun_dir.w < 0.5 || depth >= scene.shadow.w) {
        return 1.0;
    }
    let count = i32(scene.shadow.y);
    var c = count - 1;
    for (var i = count - 1; i >= 0; i = i - 1) {
        if (depth < scene.splits[i]) {
            c = i;
        }
    }
    let p = scene.cascades[c] * vec4<f32>(world, 1.0);
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || p.z >= 1.0) {
        return 1.0;
    }
    let tile = vec2<f32>(f32(c % 2), f32(c / 2));
    // Half a texel off the tile's edge: the comparison is filtered, and past it lies another cascade.
    let half_texel = vec2<f32>(scene.shadow.x);
    let at = (tile + clamp(uv, half_texel, 1.0 - half_texel)) * 0.5;
    let lit = textureSampleCompareLevel(shadow_map, shadow_sampler, at, p.z);
    return mix(lit, 1.0, smoothstep(scene.shadow.z, scene.shadow.w, depth));
}

// The mist's and near haze's phase towards the key light: mostly even, with the forward glow
// `scene.fog.w` asks for. Must match `mist_light` in air_high.wgsl.
fn mist_phase(c: f32) -> f32 {
    return 1.0 / (4.0 * PI) + scene.fog.w * phase_hg(c, MIST_G);
}

// The sky's mean radiance, lighting the mist evenly.
fn mist_ambient() -> vec3<f32> {
    return 0.5 * (sh_irradiance(vec3<f32>(0.0, 1.0, 0.0)) + sh_irradiance(vec3<f32>(0.0, -1.0, 0.0)));
}

// Value noise over space, 0..1, smooth.
fn fog_hash(p: vec3<f32>) -> f32 {
    return fract(sin(dot(p, vec3<f32>(127.1, 311.7, 74.7))) * 43758.5453);
}

fn fog_noise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let s = f * f * (3.0 - 2.0 * f);
    let a = mix(fog_hash(i), fog_hash(i + vec3<f32>(1.0, 0.0, 0.0)), s.x);
    let b = mix(fog_hash(i + vec3<f32>(0.0, 1.0, 0.0)), fog_hash(i + vec3<f32>(1.0, 1.0, 0.0)), s.x);
    let c = mix(fog_hash(i + vec3<f32>(0.0, 0.0, 1.0)), fog_hash(i + vec3<f32>(1.0, 0.0, 1.0)), s.x);
    let d = mix(fog_hash(i + vec3<f32>(0.0, 1.0, 1.0)), fog_hash(i + vec3<f32>(1.0, 1.0, 1.0)), s.x);
    return mix(mix(a, b, s.y), mix(c, d, s.y), s.z);
}

// A turn between octaves, so the noise's lattice never lines up with the axes (value noise on
// one lattice reads as blocks).
const FOG_TURN: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(0.0, 0.8, 0.6),
    vec3<f32>(-0.8, 0.36, -0.48),
    vec3<f32>(-0.6, -0.48, 0.64),
);

// How much of fog blob `b` there is at `p`, 0..1 of its heart's: thinning smoothly to nothing at
// its radius, broken into billows (three octaves of noise, each turned, drifting upwards with
// time) as its noise asks.
fn fog_share(b: AirFogBlob, p: vec3<f32>) -> f32 {
    let q = (p - b.centre.xyz) / b.centre.w;
    let r2 = dot(q, q);
    if (r2 >= 1.0) {
        return 0.0;
    }
    var share = (1.0 - r2) * (1.0 - r2);
    if (b.emission.a > 0.0) {
        let rise = vec3<f32>(0.0, -scene.wind.z * 0.25, 0.0);
        let a = FOG_TURN * (q * 1.8 + b.centre.xyz * 0.37) + rise;
        let c = FOG_TURN * (a * 2.03) + 17.0;
        let e = FOG_TURN * (c * 2.01) - 5.0;
        let billows = fog_noise(a) * 0.55 + fog_noise(c) * 0.3 + fog_noise(e) * 0.15;
        share = share * mix(1.0, clamp(billows * 1.8 - 0.4, 0.0, 1.0), clamp(b.emission.a, 0.0, 1.0));
    }
    return share;
}

// Places along a column the key light's shadow is looked up at, whatever slices share them: a post's
// shaft is narrower than a far slice is deep.
const SHAFT_LOOKUPS: i32 = 128;
// A slice that hides less than this of what is behind it is looked up once: no shaft shows in it.
const SHAFT_LEAST: f32 = 0.002;

// The volumetric light: the mist (`scene.fog`) and the ground haze within `scene.air.y` of the
// camera, by view depth, slice `k` of `n` ending at reach · ((k + 1) / n)². Lit by the key light
// where the shadow map and the clouds let it through, by the sky, and by the local lights (their
// clusters', through their hero shadows).
@compute @workgroup_size(8, 8, 1)
fn air_volume(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_3d);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let d = column_ray(id.xy, size.xy);
    let eye = view.eye.xyz;
    let forward = -vec3<f32>(view.view[0][2], view.view[1][2], view.view[2][2]);
    let along = max(dot(d, forward), 0.05);
    let reach = scene.air.y;
    let sun = scene.sun_color.rgb;
    let phase = mist_phase(dot(d, scene.sun_dir.xyz));
    let ambient = mist_ambient();
    // The clouds' shadow changes slowly: twice per column, blended between.
    let cloud_near = cloud_shadow(eye + d * (reach * 0.1 / along));
    let cloud_far = cloud_shadow(eye + d * (reach / along));
    let haze = scene.ozone.w * 0.001;
    let haze_scatter = scene.aerosol.rgb * haze;
    var light = vec3<f32>(0.0);
    var kept = 1.0;
    let slices = f32(size.z);
    var z0 = 0.0;
    // The fog this column's ray passes through, within reach.
    var fog: array<u32, 8>;
    var fogs = 0u;
    for (var i = 0u; i < min(air_fog.count.x, 32u) && fogs < COLUMN_FOG; i = i + 1u) {
        let b = air_fog.blobs[i];
        let to = b.centre.xyz - eye;
        let t = dot(to, d);
        let r = b.centre.w;
        if (dot(to, to) - t * t < r * r && t + r > 0.0 && (t - r) * along < reach) {
            fog[fogs] = i;
            fogs = fogs + 1u;
        }
    }
    for (var k = 0u; k < size.z; k = k + 1u) {
        let f = f32(k + 1u) / slices;
        let z1 = reach * f * f;
        let z = 0.5 * (z0 + z1);
        let p = eye + d * (z / along);
        let dt = (z1 - z0) / along;
        let front = z0;
        z0 = z1;
        let mist = scene.fog.x * exp(clamp(-scene.fog.z * (p.y - scene.fog.y), -40.0, 10.0));
        let low = haze * exp(clamp(-p.y * HAZE_FALLOFF, -40.0, 10.0));
        var extinction = mist + low;
        var scatter = vec3<f32>(mist) + haze_scatter * (low / max(haze, 1e-9));
        // The fog effects bring: more medium, scattering by its albedo, and its own light.
        var glow = vec3<f32>(0.0);
        for (var j = 0u; j < fogs; j = j + 1u) {
            let b = air_fog.blobs[fog[j]];
            let share = fog_share(b, p);
            extinction = extinction + b.albedo.a * share;
            scatter = scatter + b.albedo.rgb * (b.albedo.a * share);
            glow = glow + b.emission.rgb * share;
        }
        if (extinction <= 1e-7) {
            light = light + kept * glow * dt;
            textureStore(out_3d, vec3<u32>(id.xy, k), vec4<f32>(light, kept));
            continue;
        }
        let lookups = select(1, max(SHAFT_LOOKUPS / i32(size.z), 1), extinction * dt > SHAFT_LEAST);
        var shade = 0.0;
        for (var s = 0; s < lookups; s = s + 1) {
            let at = mix(front, z1, (f32(s) + 0.5) / f32(lookups));
            shade = shade + volume_shadow(eye + d * (at / along), at) / f32(lookups);
        }
        shade = shade * mix(cloud_near, cloud_far, f);
        var source = sun * (phase * shade) + ambient;
        source = source + point_glow(p);
        let step = exp(-extinction * dt);
        light = light + kept * (scatter * source + glow) * (1.0 - step) / extinction;
        kept = kept * step;
        textureStore(out_3d, vec3<u32>(id.xy, k), vec4<f32>(light, kept));
    }
}
