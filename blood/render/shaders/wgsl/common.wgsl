// Shared by every scene shader: the per-pass view, the scene lighting, and the shading model
// (GGX specular, Burley diffuse, wrapped subsurface, Charlie sheen, Kajiya-Kay strands, sky
// ambient from spherical harmonics, a prefiltered-sky specular environment, cascaded shadows,
// screen-space ambient occlusion, cumulus clouds and their shadows, haze and valley mist), plus
// value noise with derivatives and wind for procedural surfaces. Prepended to scene.wgsl, static_mesh.wgsl,
// model.wgsl and sky.wgsl.

const PI: f32 = 3.14159265;

// sRGB as linear light: ig.math's `srgb_to_linear`, clamped to 0..1 first (render's
// shaders/library_tests.blood holds every shader's copy to this text).
fn srgb_decode(c: vec3<f32>) -> vec3<f32> {
    let s = saturate(c);
    return select(pow((s + 0.055) / 1.055, vec3<f32>(2.4)), s / 12.92, s <= vec3<f32>(0.04045));
}

// A direction from the octahedron (-1..1 each way): `ig.math.from_octahedral`, what
// that crate's `octahedral` and its quantisations store (math/packed.blood `octahedral_snorm`, the
// impostors' baked normals, the strands' volume normals).
fn octahedral_decode(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x += select(t, -t, n.x >= 0.0);
    n.y += select(t, -t, n.y >= 0.0);
    return normalize(n);
}

// One render pass's camera (main view, or one shadow cascade). 256-byte slots, dynamic offset.
struct View {
    view_proj: mat4x4<f32>,
    // Unjittered inverse, for sky rays.
    inv_view_proj: mat4x4<f32>,
    // World → view.
    view: mat4x4<f32>,
    // xyz: camera position.
    eye: vec4<f32>,
    // x, y: target size in pixels; z: outline width in pixels; w: tan(fov_y / 2)
    viewport: vec4<f32>,
    // xyz: what the camera looks at; w: 1 when foliage between them dissolves (a near target)
    subject: vec4<f32>,
    // x: how much of the wind's sway this view draws (0: what sways is drawn as it stands); y, z
    // (the camera's): a depth d read back is at view depth y / (d + z)
    wind: vec4<f32>,
};

// A volume shadowing the scene (effects/volumes.blood `volume_casters`): the rows of the world to its
// own space, where it is a unit ball, or an infinite unit cylinder about y cut at ±1 (a column); and
// the way to the key light in that space (xyz), with its extinction a metre at its heart (w; negative:
// a column).
struct VolumeCaster {
    x: vec4<f32>,
    y: vec4<f32>,
    z: vec4<f32>,
    way: vec4<f32>,
};

const VOLUME_CASTERS: u32 = 8u;

struct Scene {
    // xyz: unit direction towards the sun; w: 1 if shadows are on
    sun_dir: vec4<f32>,
    // rgb: sun irradiance; w: cosine of the sun disc's angular radius
    sun_color: vec4<f32>,
    light_dir: array<vec4<f32>, 3>,
    light_color: array<vec4<f32>, 3>,
    // rgb: sky radiance straight up; w: number of extra lights
    zenith: vec4<f32>,
    // rgb: sky radiance at the horizon; w: haze density per metre (at height 0)
    horizon: vec4<f32>,
    // rgb: radiance from below the horizon; w: haze (sun glow) strength
    ground: vec4<f32>,
    // Diffuse sky light as order-2 spherical harmonics, pre-convolved: irradiance / π.
    sh: array<vec4<f32>, 9>,
    cascades: array<mat4x4<f32>, 4>,
    // View distance where each cascade ends.
    splits: vec4<f32>,
    // x: 1 / atlas size; y: cascade count; z: distance where shadows start fading; w: max distance
    shadow: vec4<f32>,
    // World size of one shadow texel, per cascade.
    texel: vec4<f32>,
    // x: screen-space AO on (1) or off (0); y: AO strength; z: rim strength; w: sun disc on
    params: vec4<f32>,
    // Mist. x: density per metre at height y; z: how fast it thins upwards, per metre; w: sun glow
    fog: vec4<f32>,
    // The mist's deck, its top seen from above as a sea of cloud (data/lighting.blood `Deck`): x the
    // height its billows heap up from, y how high they heap, z 1 / their size, w 1 when it is drawn;
    // and its clearing: x, z and a radius (0: none).
    deck: vec4<f32>,
    deck_clear: vec4<f32>,
    // x: coverage 0..1; y: altitude (world Y); z: features per metre; w: shadow strength
    clouds: vec4<f32>,
    // xy: wind velocity over the ground (x, z), metres per second; z: time in seconds
    wind: vec4<f32>,
    // Local lights. x: how many `points` holds (`Fallback`'s steady few, light/steady.blood `Steady`;
    // `High` reads its clusters instead, lights_high.wgsl); y: how far into the evening it is,
    // 0 by day to 1 once the lamps are lit (`Lighting.lamps`).
    point_info: vec4<f32>,
    points: array<LocalLight, 8>,
    // A cloud around the camera (smoke it stands in): rgb its colour, a its density per metre
    // (0: none). Everything seen through it fades into it with distance.
    veil: vec4<f32>,
    // Where the grass is burnt (`burn_map`): xy the map's corner (world x, z), z texels per metre,
    // w texels per side (0: no map).
    burns: vec4<f32>,
    // x: eye light, the peak brightness of catchlights in glossy coats (0 off); y: 1 when
    // contact shadows are drawn (in the occlusion target's b); zw: the handover's band (`handed_over`)
    look: vec4<f32>,
    // The weather (data/weather.blood `Weather`): x rain, y snow, z wetness, w snow cover, all 0..1.
    weather: vec4<f32>,
    // x: lightning flash 0..1; y: 1 when the shelter map holds what is overhead; z: one of its
    // texels, in uv; w: how far it reaches either side of its centre, metres.
    weather2: vec4<f32>,
    // The shelter map's view: the opaque scene around the camera seen from straight above.
    shelter: mat4x4<f32>,
    // The atmosphere (light/atmosphere.blood, air.wgsl), all per km. x: 1 when the sky and the air are
    // drawn from it, -1 for a panorama (`High`); y: the volumetric light's reach, metres (0: none);
    // z: where the aerial perspective's haze starts, metres; w: the aerial perspective's reach,
    // metres.
    air: vec4<f32>,
    // rgb: Rayleigh scattering at the ground; w: the aerosols' forward scattering (g).
    rayleigh: vec4<f32>,
    // rgb: aerosols' scattering at the ground; w: their (grey) extinction.
    mie: vec4<f32>,
    // rgb: ozone's absorption at its peak; w: the ground haze's (grey) extinction at Y 0.
    ozone: vec4<f32>,
    // rgb: the share of what aerosols and haze stop that they scatter; w: the stars' brightness.
    aerosol: vec4<f32>,
    // rgb: the ground's albedo; w: the eye's altitude, km.
    albedo: vec4<f32>,
    // xyz: towards the sun (whatever the key light is); w: 1 to draw the sun and moon discs.
    sun_air: vec4<f32>,
    // rgb: the sun's irradiance above the air.
    solar: vec4<f32>,
    // xyz: towards the moon.
    moon_air: vec4<f32>,
    // rgb: the moon's irradiance above the air.
    lunar: vec4<f32>,
    // How far the weather moved the sky's zenith and horizon off the model's own (1: not at all).
    sky_zenith: vec4<f32>,
    sky_horizon: vec4<f32>,
    // rgb: the night sky's own glow.
    night: vec4<f32>,
    // A storm's deck of cloud under the sky's (light/storm.blood, storm.wgsl): 0 its centre (x, z), its
    // base (world Y), its thickness; 1 its reach, its tear's, its rim's width, its pouches' depth;
    // 2 its albedo, 1 / its features' size; 3 the glow under its middle, its spin; 4 x its rain,
    // yzw the key light over it; 5 its heart's radius, how far lower it hangs, how much darker;
    // 6.. a flash of lightning in it each (x, z, radius, intensity). All 0: none.
    storm: array<vec4<f32>, 10>,
    // The Flat path's grade (`encode_hdr`): x exposure, y contrast, z saturation; and the white
    // balance (rgb), w: 1 for linear tone mapping.
    display: vec4<f32>,
    balance: vec4<f32>,
    // The way kept clear to the picture's subject (`Clearing`): xyz its far end, w its radius in
    // metres (0: none). Its near end is the camera's eye.
    clearing: vec4<f32>,
    // The night's grade of dim light for the Flat path (`night_dim` in tone.wgsl).
    dim: vec4<f32>,
    // The volumes' shadows on the scene (`volumes_shadow`, effects/volumes.blood `volume_casters`): x
    // how many.
    caster_info: vec4<f32>,
    casters: array<VolumeCaster, 8>,
    // The light on screen (screen_light.wgsl): world → clip space as the last picture was seen; x the
    // steps of a surface's reflection (0: none), y the roughest surface that reflects, z how strongly
    // the picture's light bounces (0: none), w 1 while there is a picture.
    previous: mat4x4<f32>,
    screen: vec4<f32>,
    // x: how fast a shadow softens with its caster's distance (shadows_soft.wgsl); y: the
    // environment map's levels (0: none, `env_specular`); z: 1 with fine relief on plain surfaces
    // (`Settings.surface_detail`); w: what turns the dithers averaged over frames (0: nothing does).
    detail: vec4<f32>,
    // x: how much of the ground's hollows stands under water (data/lighting.blood `puddles`).
    ground_water: vec4<f32>,
    // How far the wind has carried the air so far (base/wind.blood): xy along x and z, z how long its way
    // was, metres; w the heading of what runs in rows (`kept_heading`). What drifts on the wind reads
    // this, never `wind * time`, which leaps across the picture whenever the wind changes.
    carried: vec4<f32>,
};

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> scene: Scene;
@group(0) @binding(3) var shadow_sampler: sampler_comparison;
// What is read rather than worked out (base/baked.blood): the noise lattice, then the leaf cards' shapes.
@group(0) @binding(17) var baked_maps: texture_2d_array<f32>;
@group(0) @binding(18) var baked_sampler: sampler;

// ---- HDR storage ------------------------------------------------------------------------------
// The scene target holds c / (1 + max(c)): the multisample resolve then averages bounded values,
// so a bright highlight cannot alias a whole edge (Karis), and an 8-bit fallback target still
// covers the whole range. Post-processing decodes it.
//
// Only finite, non-negative light goes in. A NaN (0/0, the power of a negative number) or an
// infinity from one pixel's shading would not stay one pixel: bloom's downsample chain spreads
// it over a whole texel of each coarser level and the composite turns it black, so it shows as
// black blocks a few hundred pixels across that flicker as the scene moves. Which inputs make
// one is up to the GPU and its shader compiler, so a frame clean on one machine can be full of
// them on another. Light below zero is no light (and in a half-float target, far enough below
// zero it becomes an infinity).

// `c` with NaN and -infinity as 0, +infinity as very bright. Tested on the bits: WGSL lets a
// compiler assume floats are finite, so `x != x` may be compiled away.
fn finite_light(c: vec3<f32>) -> vec3<f32> {
    let bits = bitcast<vec3<u32>>(c);
    let special = (bits & vec3<u32>(0x7f800000u)) == vec3<u32>(0x7f800000u);
    let bright = select(vec3<f32>(0.0), vec3<f32>(1.0e4), bits == vec3<u32>(0x7f800000u));
    return max(select(c, bright, special), vec3<f32>(0.0));
}

fn encode_hdr(light: vec3<f32>) -> vec4<f32> {
    let c = finite_light(light);
    if (FLAT) {
        // The Flat path writes the display itself (an sRGB target): the composite's grade, AgX
        // and the look, here instead (`Settings.flat`).
        let g = scene.display;
        let exposed = c * g.x;
        let dim = night_dim(exposed, scene.dim);
        if (scene.balance.w > 0.5) {
            return vec4<f32>(linear_grade(exposed * scene.balance.rgb * dim.rgb, dim.w, g.z), 1.0);
        }
        let sigmoid = night_grey(agx_base(exposed * scene.balance.rgb * dim.rgb, g.y), dim.w);
        return vec4<f32>(clamp(agx_look(sigmoid, g.z), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
    }
    let m = max(c.r, max(c.g, c.b));
    return vec4<f32>(c / (1.0 + m), 1.0);
}

// ---- noise --------------------------------------------------------------------------------------
// Presentation only (any math is fine here): integer-hashed value noise with analytic
// derivatives (Quílez), fractal sums of it, and a cell pattern. World-space, so nothing tiles.

fn pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// 0..1 for an integer lattice point.
fn hash2(p: vec2<i32>) -> f32 {
    let u = bitcast<vec2<u32>>(p);
    return f32(pcg(u.x + pcg(u.y + 0x9e3779b9u)) >> 8u) * (1.0 / 16777216.0);
}

// Value noise in -1..1 and its gradient: (value, d/dx, d/dy).
fn noise_d(p: vec2<f32>) -> vec3<f32> {
    let cell = floor(p);
    let i = vec2<i32>(cell);
    let f = p - cell;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let du = 30.0 * f * f * (f * (f - 2.0) + 1.0);
    let corners = lattice(i);
    let a = corners.x;
    let b = corners.y;
    let c = corners.z;
    let d = corners.w;
    let k1 = b - a;
    let k2 = c - a;
    let k4 = a - b - c + d;
    let value = a + k1 * u.x + k2 * u.y + k4 * u.x * u.y;
    let grad = du * vec2<f32>(k1 + k4 * u.y, k2 + k4 * u.x);
    return vec3<f32>(value * 2.0 - 1.0, grad * 2.0);
}

fn noise(p: vec2<f32>) -> f32 {
    return noise_d(p).x;
}

// How large an output pixel is beside a pixel of what is drawn: 1, or under temporal anti-aliasing the
// render scale (`view.wind.w`, light/temporal.blood), whose history resolves detail finer than one frame's
// pixels. Procedural surfaces are filtered by it, and textures biased by its logarithm.
fn output_pixel() -> f32 {
    return exp2(view.wind.w);
}

// Fractal sum of `octaves` (each half the size, rotated) with its gradient. Octaves finer than
// about two pixels fade out: `footprint` is the size of a pixel in units of `p`.
fn fbm_d(p: vec2<f32>, octaves: i32, footprint: f32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    var amplitude = 0.5;
    var m = mat2x2<f32>(1.0, 0.0, 0.0, 1.0);
    let turn = mat2x2<f32>(0.8, 0.6, -0.6, 0.8) * 2.03;
    var frequency = 1.0;
    for (var i = 0; i < octaves; i = i + 1) {
        let fade = clamp(1.6 - footprint * frequency * 1.2, 0.0, 1.0);
        if (fade <= 0.0) {
            break;
        }
        let n = noise_d(m * p);
        sum = sum + vec3<f32>(n.x, transpose(m) * n.yz) * amplitude * fade;
        amplitude = amplitude * 0.5;
        frequency = frequency * 2.03;
        m = turn * m;
    }
    return sum;
}

fn fbm(p: vec2<f32>, octaves: i32) -> f32 {
    var sum = 0.0;
    var amplitude = 0.5;
    var q = p;
    for (var i = 0; i < octaves; i = i + 1) {
        sum = sum + noise(q) * amplitude;
        amplitude = amplitude * 0.5;
        q = mat2x2<f32>(0.8, 0.6, -0.6, 0.8) * q * 2.03;
    }
    return sum;
}

// `fbm` as a pixel `footprint` across sees it (in units of `p`): what is too fine for it fades to the
// mean, and is not worked out.
fn fbm_seen(p: vec2<f32>, octaves: i32, footprint: f32) -> f32 {
    return fbm_d(p, octaves, footprint).x;
}

// Cells (stones, pebbles): the nearest cell's centre and random id, and how far the point is from
// the border with the next cell.
struct Cell {
    // From the point to the nearest cell's centre, in units of `p`.
    offset: vec2<f32>,
    // Distance to the border with the next nearest cell.
    border: f32,
    // The nearest cell's random 0..1.
    id: f32,
};

fn cells(p: vec2<f32>) -> Cell {
    let cell = floor(p);
    let f = p - cell;
    var nearest = 8.0;
    var second = 8.0;
    var out: Cell;
    for (var j = -1; j <= 1; j = j + 1) {
        for (var i = -1; i <= 1; i = i + 1) {
            let o = vec2<f32>(f32(i), f32(j));
            let k = vec2<i32>(cell + o);
            let site = cell_site(k);
            let centre = o + site.xy * 0.8 + 0.1;
            let d = length(centre - f);
            if (d < nearest) {
                second = nearest;
                nearest = d;
                out.offset = centre - f;
                out.id = site.z;
            } else if (d < second) {
                second = d;
            }
        }
    }
    out.border = (second - nearest) * 0.5;
    return out;
}

// Value noise in three dimensions, -1..1 (the clouds' billows, which change with height as well;
// the guides' drift).
fn cloud_noise3(p: vec3<f32>) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let k = bitcast<vec3<u32>>(vec3<i32>(cell));
    let x0 = k.x * 1597334677u;
    let x1 = (k.x + 1u) * 1597334677u;
    let y0 = k.y * 3812015801u;
    let y1 = (k.y + 1u) * 3812015801u;
    let z0 = k.z * 2654435761u;
    let z1 = (k.z + 1u) * 2654435761u;
    let a = mix(f32(pcg(x0 ^ y0 ^ z0) >> 8u), f32(pcg(x1 ^ y0 ^ z0) >> 8u), u.x);
    let b = mix(f32(pcg(x0 ^ y1 ^ z0) >> 8u), f32(pcg(x1 ^ y1 ^ z0) >> 8u), u.x);
    let c = mix(f32(pcg(x0 ^ y0 ^ z1) >> 8u), f32(pcg(x1 ^ y0 ^ z1) >> 8u), u.x);
    let d = mix(f32(pcg(x0 ^ y1 ^ z1) >> 8u), f32(pcg(x1 ^ y1 ^ z1) >> 8u), u.x);
    return mix(mix(a, b, u.y), mix(c, d, u.y), u.z) * (2.0 / 16777216.0) - 1.0;
}

// ---- wind ---------------------------------------------------------------------------------------

// The way what runs in rows (waves, a field's swell) runs: the wind's as the live frames began, kept
// as it turns (base/wind.blood).
fn kept_heading() -> vec2<f32> {
    return vec2<f32>(cos(scene.carried.w), sin(scene.carried.w));
}

// How far a vertex that sways by `sway` (0 rigid; 1 a long branch tip or a grass blade's tip)
// moves in the wind now. `anchor` is where its plant stands, so a whole plant bends together
// while gusts roll across the land; leaves flutter on top.
fn wind_offset(world: vec3<f32>, anchor: vec3<f32>, sway: f32) -> vec3<f32> {
    let velocity = scene.wind.xy;
    let speed = length(velocity);
    if (sway <= 0.0 || speed < 1e-3) {
        return vec3<f32>(0.0);
    }
    let t = scene.wind.z;
    let dir = velocity / speed;
    let along = dot(anchor.xz, dir);
    let phase = dot(anchor.xz, vec2<f32>(0.37, 0.71));
    let gust = 0.6 + 0.4 * sin(t * 0.8 - along * 0.07) * (0.6 + 0.4 * sin(t * 0.31 + phase * 0.1));
    let sway_wave = 0.75 + 0.25 * sin(t * 1.7 + phase);
    let bend = dir * speed * 0.045 * gust * sway_wave;
    let flutter_phase = dot(world, vec3<f32>(1.9, 2.7, 1.3));
    let flutter = vec3<f32>(sin(t * 6.3 + flutter_phase), sin(t * 5.1 + flutter_phase * 1.3) * 0.6,
        cos(t * 5.7 + flutter_phase * 0.9)) * (0.006 * speed * gust);
    let offset = vec3<f32>(bend.x, 0.0, bend.y) + flutter;
    // Bending shortens the reach a little, so tips dip rather than stretch.
    return (offset - vec3<f32>(0.0, dot(bend, bend) * 0.35 * sway, 0.0)) * sway;
}

// ---- sky ----------------------------------------------------------------------------------------

// Henyey-Greenstein phase function.
fn phase_hg(cos_angle: f32, g: f32) -> f32 {
    return (1.0 - g * g) / (4.0 * PI * pow(max(1.0 + g * g - 2.0 * g * cos_angle, 1e-4), 1.5));
}

// Whether the sky and the air are drawn from the atmosphere's tables (air_high.wgsl). Only on
// `High`, where the tier's file binds them.
fn air_drawn() -> bool {
    return TIER == TIER_HIGH && scene.air.x > 0.5;
}

// The sky's radiance in direction `d` (unit), with the sun disc if `disc`, without clouds or
// transient lightning flashes (for temporal cloud history).
fn sky_radiance_steady(d: vec3<f32>, disc: bool) -> vec3<f32> {
    if (TIER == TIER_HIGH && scene.air.x < 0.0) {
        return panorama_sky(d);
    }
    var stars = vec3<f32>(0.0);
    if (disc && scene.aerosol.w > 0.0) {
        stars = night_stars(d);
    }
    if (air_drawn()) {
        let through = air_transmittance(air_eye_radius(), d.y);
        return air_sky(d, disc) + stars * through;
    }
    return gradient_sky_steady(d, disc) + stars * smoothstep(0.0, 0.1, d.y);
}

// The sky's radiance in direction `d` (unit), with the sun disc if `disc`, without clouds.
fn sky_radiance(d: vec3<f32>, disc: bool) -> vec3<f32> {
    if (TIER == TIER_HIGH && scene.air.x < 0.0) {
        return panorama_sky(d);
    }
    return sky_radiance_steady(d, disc) + sky_flash(d);
}

// The samples inside cloud the sky's own march takes (sky.wgsl, clouds_reuse.wgsl); reflections
// take fewer.
const SKY_CLOUD_STEPS: i32 = 12;

// The stars, as bright as `scene.aerosol.w` (0 by day): a sparse field of points fixed in the
// sky, of every brightness and a little colour.
const STAR_CELLS: f32 = 160.0;

fn night_stars(d: vec3<f32>) -> vec3<f32> {
    let p = d * STAR_CELLS;
    let cell = floor(p);
    let k = bitcast<vec3<u32>>(vec3<i32>(cell));
    let h = pcg(k.x ^ pcg(k.y ^ pcg(k.z)));
    let chance = f32(h >> 8u) / 16777216.0;
    if (chance < 0.985) {
        return vec3<f32>(0.0);
    }
    let h2 = pcg(h);
    let centre = cell + 0.5 + (vec3<f32>(f32(h2 & 255u), f32((h2 >> 8u) & 255u), f32((h2 >> 16u) & 255u)) / 255.0 - 0.5) * 0.6;
    let r = length(p - centre);
    let bright = pow((chance - 0.985) / 0.015, 6.0) * 0.9 + 0.1;
    let warm = f32((h2 >> 24u) & 255u) / 255.0;
    let tint = mix(vec3<f32>(0.75, 0.85, 1.0), vec3<f32>(1.0, 0.88, 0.7), warm);
    return tint * (bright * scene.aerosol.w * exp(-r * r * 40.0));
}

// The gradient sky without transient lightning flash. Must match `gradient_radiance` in
// light/harmonics.blood, which projects it onto the spherical harmonics when there is no atmosphere.
fn gradient_sky_steady(d: vec3<f32>, disc: bool) -> vec3<f32> {
    let y = d.y;
    // (At most 1: a normalised direction can come out a hair longer than unit, and the power of
    // a negative number below is NaN.)
    let up = clamp(y, 0.0, 1.0);
    // The horizon is a bright band that gives way to the zenith's blue within ~30°.
    let t = 1.0 - pow(1.0 - up, 3.0);
    let sun = scene.sun_dir.xyz;
    let cos_s = dot(d, sun);
    // Rayleigh scattering: the sky's blue is deepest 90° from the sun, brighter towards it and
    // away from it.
    let rayleigh = 0.82 + 0.32 * cos_s * cos_s;
    var c = scene.horizon.rgb + (scene.zenith.rgb - scene.horizon.rgb) * t * rayleigh;
    let below = smoothstep(0.0, 0.12, -y);
    c = mix(c, scene.ground.rgb, below);
    // Haze: a wide glow around the sun and a tight aureole, fading below the horizon; the
    // horizon on the sun's side warms.
    let haze = scene.ground.w;
    let glow = phase_hg(cos_s, 0.72) + 0.25 * phase_hg(cos_s, 0.94);
    let flat_d = normalize(vec3<f32>(d.x, 0.0, d.z) + vec3<f32>(1e-5, 0.0, 0.0));
    let flat_s = normalize(vec3<f32>(sun.x, 0.0, sun.z) + vec3<f32>(1e-5, 0.0, 0.0));
    let side = 0.5 + 0.5 * dot(flat_d, flat_s);
    let band = pow(1.0 - t, 4.0) * side * side;
    c = c + scene.sun_color.rgb * haze * (glow + band * 0.06) * (1.0 - below);
    // Fade the sun disc smoothly as an overcast closes in rather than snapping it off.
    let disc_fade = 1.0 - smoothstep(0.65, 0.94, scene.clouds.x);
    if (disc && scene.params.w > 0.5 && disc_fade > 0.0) {
        let edge = scene.sun_color.w;
        let inside = smoothstep(edge - 0.00004, edge + 0.00002, cos_s);
        c = c + scene.sun_color.rgb * (60.0 * disc_fade) * inside * (1.0 - below);
    }
    return c;
}

// The cold-white light of a lightning flash, filling the sky (0 without one).
fn flash_light() -> vec3<f32> {
    return vec3<f32>(0.78, 0.84, 1.0) * (scene.weather2.x * 2.6);
}

// What it adds to the sky in direction `d`.
fn sky_flash(d: vec3<f32>) -> vec3<f32> {
    return flash_light() * (0.35 + 0.65 * clamp(d.y * 0.5 + 0.5, 0.0, 1.0));
}

// The sky's diffuse irradiance without transient lightning flashes (for temporal cloud history).
fn sh_irradiance_steady(n: vec3<f32>) -> vec3<f32> {
    let c = scene.sh;
    let r = c[0].rgb + c[1].rgb * n.y + c[2].rgb * n.z + c[3].rgb * n.x + c[4].rgb * (n.x * n.y)
        + c[5].rgb * (n.y * n.z) + c[6].rgb * (3.0 * n.z * n.z - 1.0) + c[7].rgb * (n.x * n.z)
        + c[8].rgb * (n.x * n.x - n.y * n.y);
    return max(r, vec3<f32>(0.0));
}

fn sh_irradiance(n: vec3<f32>) -> vec3<f32> {
    // A lightning flash lights everything the sky lights, more from above.
    return sh_irradiance_steady(n) + flash_light() * (0.6 + 0.4 * n.y);
}

// ---- indirect light -----------------------------------------------------------------------------
// The irradiance probes near the camera (light/probes.blood; `probe_at` and `probe_cover` follow this
// file: indirect.wgsl at `High`, a stand-in reading nothing at `Fallback`): how a point's light
// differs from the open sky's on a surface facing each way along the axes (an ambient cube), and
// how much the probes speak for it.

struct ProbeLight {
    px: vec3<f32>,
    nx: vec3<f32>,
    py: vec3<f32>,
    ny: vec3<f32>,
    pz: vec3<f32>,
    nz: vec3<f32>,
    cover: f32,
};

// Diffuse light on a surface facing `n` where the probes say `p`: the sky's, less what is in the
// way, plus what the surfaces round it throw back (irradiance / π, as `sh_irradiance`). Each
// axis's side `n` leans to counts by the square of that component (light/probes.blood `LightCube.at`).
fn ambient_light(p: ProbeLight, n: vec3<f32>) -> vec3<f32> {
    let w = n * n / max(dot(n, n), 1e-8);
    let delta = w.x * select(p.nx, p.px, n.x >= 0.0) + w.y * select(p.ny, p.py, n.y >= 0.0)
        + w.z * select(p.nz, p.pz, n.z >= 0.0);
    return max(sh_irradiance(n) + delta * p.cover, vec3<f32>(0.0));
}

// A baked occlusion of the sky (`sky`, 0..1) where the probes do not already account for it.
fn sky_occlusion(sky: f32, world: vec3<f32>, n: vec3<f32>) -> f32 {
    return mix(sky, 1.0, probe_cover(world, n));
}

// Specular light from the sky for a reflection direction: the environment map prefiltered for that
// roughness (light/environment.blood, `High`), or without one the sharp sky for smooth surfaces blending to
// its diffuse irradiance for rough ones.
fn env_specular(r: vec3<f32>, roughness: f32) -> vec3<f32> {
    if (TIER == TIER_HIGH && scene.detail.y > 0.5) {
        return environment_light(r, roughness);
    }
    let sharp = sky_radiance(r, false);
    let blurry = sh_irradiance(r);
    return mix(sharp, blurry, smoothstep(0.0, 0.75, roughness));
}

// The way most of what a rough surface facing `n` reflects comes from: `r`, leaning towards the
// normal the rougher it is (Lagarde, "Moving Frostbite to PBR").
fn reflected_way(n: vec3<f32>, r: vec3<f32>, roughness: f32) -> vec3<f32> {
    let smoothness = 1.0 - roughness;
    return normalize(mix(n, r, smoothness * (sqrt(smoothness) + roughness)));
}

// ---- shadows ------------------------------------------------------------------------------------
// The shadow maps' side (`map_shadow`) is shadows.wgsl's, or shadows_off.wgsl's; ambient occlusion
// and contact shadows (`screen_ao`, `contact_shadow`) ao.wgsl's or ao_off.wgsl's; the clouds'
// (`cloud_shadow`, `cloud_ambient`, `sky_with_clouds`) clouds_marched.wgsl's, clouds_flat.wgsl's or
// clouds_off.wgsl's.

// How much of the key light the volumes let through to `world` (effects/volumes.blood
// `volume_casters`): the optical depth along the way to the light through each, its density 1 - r²
// across its shape integrated in closed form, so a smoke column or a burst darkens the ground under it,
// softly at its edges, as much as it is thick.
fn volumes_shadow(world: vec3<f32>) -> f32 {
    let count = min(u32(scene.caster_info.x), VOLUME_CASTERS);
    var depth = 0.0;
    let p = vec4<f32>(world, 1.0);
    for (var i = 0u; i < count; i = i + 1u) {
        let c = scene.casters[i];
        var a = vec3<f32>(dot(c.x, p), dot(c.y, p), dot(c.z, p));
        var b = c.way.xyz;
        // Metres along the way to the light, from `world` on.
        var lo = 0.0;
        var hi = 1e30;
        if (c.way.w < 0.0) {
            // A column: between its ends, and round its axis only.
            if (abs(b.y) > 1e-6) {
                let t0 = (-1.0 - a.y) / b.y;
                let t1 = (1.0 - a.y) / b.y;
                lo = max(lo, min(t0, t1));
                hi = min(hi, max(t0, t1));
            } else if (abs(a.y) > 1.0) {
                continue;
            }
            a.y = 0.0;
            b.y = 0.0;
        }
        let bb = dot(b, b);
        let ab = dot(a, b);
        let inside = 1.0 - dot(a, a);
        var s0 = lo;
        var s1 = hi;
        if (bb > 1e-10) {
            // The density along the way, inside - 2 ab s - bb s², is above 0 between its roots.
            let disc = ab * ab + bb * inside;
            if (disc <= 0.0) {
                continue;
            }
            let root = sqrt(disc);
            s0 = max(s0, (-ab - root) / bb);
            s1 = min(s1, (-ab + root) / bb);
        } else if (inside <= 0.0 || hi > 1e29) {
            continue;
        }
        if (s1 <= s0) {
            continue;
        }
        let f1 = s1 * (inside - s1 * (ab + s1 * bb / 3.0));
        let f0 = s0 * (inside - s0 * (ab + s0 * bb / 3.0));
        depth = depth + abs(c.way.w) * (f1 - f0);
    }
    return exp(-depth);
}

// How much sunlight reaches `world` (1 lit, 0 shadowed): the shadow maps (cascades blended at
// their ends, fading out towards the shadow distance), the clouds and the volumes.
fn sun_shadow(world: vec3<f32>, n: vec3<f32>, distance: f32) -> f32 {
    return map_shadow(world, n, distance, true) * cloud_shadow(world) * volumes_shadow(world);
}

// How much sunlight reaches `world`, a point in the air `depth` before the eye: the shadow maps
// where their cascade holds it, else (above what they were fitted round, as smoke over a roof
// often is) all of it, under the clouds' shadows either way. What soft things (smoke, dust,
// steam, spray) are lit by, gathered once a vertex (particles.wgsl, effects.wgsl), the volumes'
// shadows with them.
fn air_shadow(world: vec3<f32>, depth: f32) -> f32 {
    return air_shadow_bare(world, depth) * volumes_shadow(world);
}

// `air_shadow` without the volumes' shadows: what a volume, which shadows itself, is lit by.
fn air_shadow_bare(world: vec3<f32>, depth: f32) -> f32 {
    let count = i32(scene.shadow.y);
    var c = count - 1;
    for (var i = count - 1; i >= 0; i = i - 1) {
        if (depth < scene.splits[i]) {
            c = i;
        }
    }
    let p = scene.cascades[max(c, 0)] * vec4<f32>(world, 1.0);
    if (count <= 0 || any(abs(p.xy) > vec2<f32>(1.0)) || p.z < 0.0) {
        return cloud_shadow(world);
    }
    return map_shadow(world, vec3<f32>(0.0, 1.0, 0.0), depth, false) * cloud_shadow(world);
}

// ---- surface shading ----------------------------------------------------------------------------

struct Surface {
    base: vec3<f32>,
    n: vec3<f32>,
    // Geometric (vertex) normal: shadow offsets and horizon occlusion.
    geometric: vec3<f32>,
    // Strand direction for anisotropic highlights.
    strand: vec3<f32>,
    roughness: f32,
    metalness: f32,
    subsurface: f32,
    sheen: f32,
    anisotropy: f32,
    // Baked occlusion (material/texture), multiplied with screen-space AO.
    occlusion: f32,
    emissive: vec3<f32>,
    rim: f32,
    // A thin clear layer (tear film, skin oil, varnish): weight 0..1 and its own roughness.
    coat: f32,
    coat_roughness: f32,
};

// Fresnel at normal incidence of a clear coat (water, tear film, sebum: n ≈ 1.33–1.45).
const COAT_F0: f32 = 0.028;

// The coat's specular lobe for light from `l`: GGX at the coat's roughness, its own Fresnel.
fn coat_lobe(s: Surface, v: vec3<f32>, l: vec3<f32>, roughness: f32) -> f32 {
    let n_l = clamp(dot(s.n, l), 0.0, 1.0);
    let n_v = clamp(abs(dot(s.n, v)), 1e-4, 1.0);
    let h = normalize(l + v);
    let a = max(roughness * roughness, 0.002);
    let f = COAT_F0 + (1.0 - COAT_F0) * pow(1.0 - clamp(dot(l, h), 0.0, 1.0), 5.0);
    return f * d_ggx(clamp(dot(s.n, h), 0.0, 1.0), a) * v_smith(n_v, n_l, a) * n_l;
}

// The least share of the light a surface lit on its geometry keeps however far its relief (a
// dressing's lean, a normal map) turns away from the light, as a fraction of what the bare
// geometry would receive (`relief_cosine`).
const RELIEF_FLOOR: f32 = 0.35;

// The cosine a surface is lit by, for a shading normal at `shading` to the light and the geometry
// at `geometric`. A shading normal stands for relief that is not in the geometry, and so casts no
// shadows of its own and has no height to hide behind: left alone, every facet it turns from a
// low light would drop to nothing, flat patches of shadow on lit ground with sharp edges where
// the lean crosses the terminator (the bump terminator problem). Where the geometry faces the
// light, its relief only shades it, smoothly, never below `RELIEF_FLOOR` of the geometry's own
// light; where it does not, the shadow maps and the terminator decide as before.
fn relief_cosine(shading: f32, geometric: f32) -> f32 {
    let lit = clamp(shading, 0.0, 1.0);
    let floor = RELIEF_FLOOR * geometric;
    // A polynomial smooth maximum of the two, blending over `floor` either side of it.
    let h = clamp(0.5 + 0.5 * (shading - floor) / max(floor, 1e-5), 0.0, 1.0);
    let raised = mix(floor, shading, h) + floor * h * (1.0 - h);
    return select(lit, clamp(raised, 0.0, 1.0), geometric > 0.0);
}

// Light arriving from direction `l` with irradiance `radiance` (already shadowed: `shadow`).
// Whether light along `l` gives `s` nothing: from behind it, on a surface that neither lets light
// through nor shines past its edge (skin, hair, a coat). Asked before a local light is worked out: a
// wall's pixels have every lamp of the rooms behind it within reach.
fn unlit_from(s: Surface, l: vec3<f32>) -> bool {
    return relief_cosine(dot(s.n, l), dot(s.geometric, l)) <= 0.0
        && s.subsurface <= 0.0 && s.anisotropy <= 0.0 && s.coat <= 0.0;
}

fn direct_light(s: Surface, v: vec3<f32>, l: vec3<f32>, radiance: vec3<f32>, shadow: f32) -> vec3<f32> {
    let n = s.n;
    let n_l_raw = dot(n, l);
    let n_l = relief_cosine(n_l_raw, dot(s.geometric, l));
    let n_v = clamp(abs(dot(n, v)), 1e-4, 1.0);
    let h = normalize(l + v);
    let n_h = clamp(dot(n, h), 0.0, 1.0);
    let l_h = clamp(dot(l, h), 0.0, 1.0);
    let a = max(s.roughness * s.roughness, 0.002);
    let f0 = mix(vec3<f32>(0.04), s.base, s.metalness);
    let mirrored = specular_albedo(s.roughness, n_v);
    let diffuse_color = s.base * (1.0 - s.metalness) * under_the_surface(mirrored);

    // Diffuse: Burley, or for subsurface materials a wrapped, colour-shifted terminator (red light
    // travels further under skin) and softened shadows.
    let wrap = s.subsurface * vec3<f32>(0.55, 0.28, 0.18);
    let wrapped = clamp((vec3<f32>(n_l_raw) + wrap) / ((vec3<f32>(1.0) + wrap) * (vec3<f32>(1.0) + wrap)), vec3<f32>(0.0), vec3<f32>(1.0));
    let soft_shadow = pow(vec3<f32>(max(shadow, 0.0)), vec3<f32>(1.0) / (vec3<f32>(1.0) + s.subsurface * vec3<f32>(1.4, 0.55, 0.35)));
    let burley_term = burley(n_v, n_l, l_h, s.roughness) * PI * n_l;
    let diffuse_term = mix(vec3<f32>(burley_term) * shadow, wrapped * soft_shadow, s.subsurface);
    var color = diffuse_color / PI * diffuse_term;

    // Specular: GGX with height-correlated Smith visibility.
    let f = f_schlick(f0, l_h);
    var spec = f * bounces_again(f0, mirrored.x) * (d_ggx(n_h, a) * v_smith(n_v, n_l, a) * n_l);
    // Hair: two strand highlights (a white one, and a shifted one tinted by the hair colour).
    if (s.anisotropy > 0.0) {
        // Strand highlights are much narrower than a surface lobe of the same roughness.
        let exponent = exp2(mix(10.0, 3.0, s.roughness));
        let primary = strand_highlight(s.strand, n, h, 0.08, exponent);
        let secondary = strand_highlight(s.strand, n, h, -0.12, exponent * 0.35);
        let lit = clamp(n_l_raw * 0.75 + 0.25, 0.0, 1.0);
        // Primary: the light's own colour off the cuticle; secondary: through the strand, tinted
        // (Scheuermann's two shifted Kajiya-Kay lobes, unnormalised as in his hair shader).
        let hair = (vec3<f32>(0.12) * primary + s.base * 0.5 * secondary) * lit;
        spec = mix(spec, hair, s.anisotropy);
    }
    color = color + spec * shadow;
    // Clear coat over it: a second, sharper lobe (on skin this is the dual-lobe look of an
    // oily layer over rough skin; on eyes, the wet glint).
    if (s.coat > 0.0) {
        color = color + vec3<f32>(coat_lobe(s, v, l, s.coat_roughness) * s.coat) * shadow;
    }

    // Sheen: Charlie distribution with Neubelt visibility, for fabric.
    if (s.sheen > 0.0) {
        let vis = 1.0 / (4.0 * (n_l + n_v - n_l * n_v) + 1e-4);
        let sheen_color = sqrt(s.base) * s.base * s.sheen * 1.5;
        color = color + sheen_color * d_charlie(n_h, max(s.roughness, 0.3)) * vis * n_l * shadow;
    }
    return color * radiance;
}

// Everything that lights a surface: sun (shadowed), extra lights, sky ambient, sky reflections,
// stylised rim, emission. `ao` is screen-space occlusion.
fn shade_surface(s: Surface, world: vec3<f32>, ao: f32, sun_shadow_amount: f32) -> vec3<f32> {
    let v = normalize(view.eye.xyz - world);
    let n = s.n;
    let n_v = clamp(abs(dot(n, v)), 1e-4, 1.0);
    let sun = scene.sun_dir.xyz;
    var color = direct_light(s, v, sun, scene.sun_color.rgb, sun_shadow_amount);
    // The Flat path's light is the sun, the sky's diffuse light under the baked occlusion and
    // sky visibility, the rim and the few local lights: no fill lights, no reflections.
    let count = select(i32(scene.zenith.w), 0, FLAT);
    for (var i = 0; i < 3; i = i + 1) {
        if (i < count) {
            color = color + direct_light(s, v, scene.light_dir[i].xyz, scene.light_color[i].rgb, 1.0);
        }
    }

    let occlusion = s.occlusion * ao;
    let f0 = mix(vec3<f32>(0.04), s.base, s.metalness);
    // Diffuse sky light, and the probes' (what is in the way, what bounces back), under the
    // clouds; subsurface materials bleed a little more into occluded areas.
    let probe = probe_at(world, s.geometric);
    var irradiance = ambient_light(probe, n);
    if (air_drawn()) {
        irradiance = irradiance * cloud_ambient(world);
    }
    let diffuse_ao = mix(occlusion, sqrt(occlusion), s.subsurface * 0.6);
    // And what the surfaces on screen round it bounce onto it, in place of the sky they hide.
    let through = under_the_surface(specular_albedo(s.roughness, n_v));
    color = color + s.base * (1.0 - s.metalness) * through
        * (irradiance * diffuse_ao + screen_bounce(world) * s.occlusion);
    if (FLAT) {
        // The sky's reflection as its diffuse light seen the mirrored way (no prefiltered map),
        // so metal and gloss still read.
        color = color + env_brdf(f0, s.roughness, n_v) * sh_irradiance(reflect(-v, n)) * occlusion;
        let fresnel = pow(1.0 - n_v, 4.0);
        let rim_light = irradiance * 0.6 + scene.sun_color.rgb * 0.12 * sun_shadow_amount * clamp(dot(n, sun) + 0.5, 0.0, 1.0);
        color = color + s.base * 0.5 * rim_light * fresnel * s.rim * scene.params.z * occlusion;
        return color + point_lights(s, world, v) + s.emissive;
    }
    // Reflections: of what is on screen where a ray finds it, else of the sky (with horizon and
    // specular occlusion), as much of it as the probes see that way, and of what they see in its
    // place.
    let r = reflected_way(n, reflect(-v, n), s.roughness);
    let horizon = clamp(1.0 + dot(r, s.geometric), 0.0, 1.0);
    let spec_occlusion = clamp(pow(n_v + occlusion, exp2(-16.0 * s.roughness - 1.0)) - 1.0 + occlusion, 0.0, 1.0);
    let open_sky = dot(sh_irradiance(r), vec3<f32>(0.2126, 0.7152, 0.0722));
    let around = ambient_light(probe, r);
    let seen_sky = dot(around, vec3<f32>(0.2126, 0.7152, 0.0722));
    let reflected = select(1.0, clamp(seen_sky / max(open_sky, 1e-4), 0.0, 1.0), probe.cover > 0.0);
    let throws = env_brdf(f0, s.roughness, n_v) * (1.0 - 0.5 * s.anisotropy);
    let open = env_specular(r, s.roughness) * reflected
        + max(around - sh_irradiance(r) * reflected, vec3<f32>(0.0)) * step(1e-6, probe.cover);
    let found = screen_reflection(world, s.geometric, r, s.roughness, max(throws.r, max(throws.g, throws.b)));
    color = color + mix(open * horizon * horizon * spec_occlusion, found.rgb * s.occlusion, found.a) * throws;
    if (s.coat > 0.0) {
        let coat_env = env_specular(r, s.coat_roughness) * env_brdf(vec3<f32>(COAT_F0), s.coat_roughness, n_v);
        color = color + coat_env * s.coat * horizon * horizon * spec_occlusion;
        // The eye light: a soft source just above and to the right of the lens that lights
        // nothing but sharp coats, so eyes carry a catchlight from wherever they are seen. Its
        // lobe is widened to the size of a soft box and normalised to the light's brightness.
        let eye_light = scene.look.x * smoothstep(0.35, 0.12, s.coat_roughness);
        if (eye_light > 0.0) {
            let right = vec3<f32>(view.view[0][0], view.view[1][0], view.view[2][0]);
            let up = vec3<f32>(view.view[0][1], view.view[1][1], view.view[2][1]);
            let l = normalize(v + up * 0.32 + right * 0.2);
            let size = max(s.coat_roughness, 0.24);
            let a = size * size;
            let h = normalize(l + v);
            let peak = d_ggx(clamp(dot(n, h), 0.0, 1.0), a) * PI * a * a;
            color = color + vec3<f32>(peak * eye_light * s.coat * 4.0 * clamp(dot(n, l), 0.0, 1.0)) * mix(1.0, occlusion, 0.5);
        }
    }
    if (s.sheen > 0.0) {
        color = color + sqrt(s.base) * s.base * s.sheen * irradiance * 0.15 * occlusion;
    }

    // Stylised rim: a thin band of sky light along the silhouette, stronger where the sun is.
    let fresnel = pow(1.0 - n_v, 4.0);
    let rim_light = irradiance * 0.6 + scene.sun_color.rgb * 0.12 * sun_shadow_amount * clamp(dot(n, sun) + 0.5, 0.0, 1.0);
    color = color + s.base * 0.5 * rim_light * fresnel * s.rim * scene.params.z * occlusion;

    color = color + point_lights(s, world, v);
    return color + s.emissive;
}

// ---- local lights ---------------------------------------------------------------------------------
// Fires, lamps, lit windows and flashes lighting what is around them (light/local.blood). Irradiance
// falls off with the square of the distance (softened inside half a metre) and is windowed to
// reach nothing at the light's radius; a spot is cut to its cone, a paper lantern shaped by its
// paper. Which lights a point sees is each tier's own (lights_high.wgsl: its cluster's;
// lights_fallback.wgsl: the steady few in `scene.points`), which also define `point_lights`
// and `point_diffuse`.

// One local light (data/lights.blood `GpuLight`).
struct LocalLight {
    // xyz: position; w: radius, metres
    position: vec4<f32>,
    // rgb: colour × intensity (irradiance at 1 m); w: shape (0 bare, 1 paper)
    color: vec4<f32>,
    // xyz: a spot's direction; w: the cosine of its outer half-angle (-2: no cone)
    axis: vec4<f32>,
    // x: 1 / (cos inner - cos outer); y: its hero shadow's tile (-1: none)
    extra: vec4<f32>,
};

const FALLBACK_LIGHTS: i32 = 8;

fn point_falloff(d2: f32, radius: f32) -> f32 {
    let f = d2 / max(radius * radius, 1e-4);
    let window = clamp(1.0 - f * f, 0.0, 1.0);
    return window * window / (d2 + 0.25);
}

// A hanging paper lantern's light going out along `d` (unit, from the lantern): its base
// darkens what is right under it, its open top lights what is over it brightly, and its ribs
// band the light faintly round its sides.
fn paper_shape(d: vec3<f32>) -> f32 {
    let y = clamp(d.y, -1.0, 1.0);
    let base = mix(0.15, 1.0, smoothstep(-0.97, -0.78, y));
    let top = 1.0 + 0.7 * smoothstep(0.8, 0.97, y);
    let rib = 0.5 + 0.5 * cos(asin(y) * 16.0);
    let ribs = 1.0 - 0.2 * rib * rib * rib * rib * smoothstep(0.97, 0.6, abs(y));
    return base * top * ribs;
}

// The local lights at a point gathered as one (each tier's `point_gathered`), for soft things
// lit as a whole, once a vertex: their irradiance / π summed, and the way most of it comes from
// as long as how much of it does (the sum of the ways weighted by brightness, over that
// brightness: 1 all from one way, 0 evenly from every way). Unshadowed.
struct Gathered {
    light: vec3<f32>,
    way: vec3<f32>,
};

// The lamps' light a soft thing scatters back (`Gathered.light`): all of it up to
// `SOFT_LAMPS_EVEN`, then ever less, never past `SOFT_LAMPS_MOST`. A light in the midst of smoke
// is spread through its depth, so a flash inside a cloud shows its folds and never a white blot.
const SOFT_LAMPS_EVEN: f32 = 1.0;
const SOFT_LAMPS_MOST: f32 = 3.0;
fn soft_lamps(light: vec3<f32>) -> vec3<f32> {
    let bright = max(light.r, max(light.g, light.b));
    let over = max(bright - SOFT_LAMPS_EVEN, 0.0);
    let room = SOFT_LAMPS_MOST - SOFT_LAMPS_EVEN;
    return light * ((min(bright, SOFT_LAMPS_EVEN) + room * (1.0 - exp(-over / room))) / max(bright, 1e-4));
}

// One more light, `a`, gathered into `g` (its brightness summed into `total`).
fn gather(g: Gathered, total: ptr<function, f32>, a: LightAt) -> Gathered {
    let bright = dot(a.irradiance, vec3<f32>(0.2126, 0.7152, 0.0722));
    *total = *total + bright;
    return Gathered(g.light + a.irradiance, g.way + a.l * bright);
}

// What lights gathered as one (`Gathered`) give a soft surface facing `n`, wrapped by `wrap`: as
// `point_diffuse` does where one light gives it all, the mean over every facing where it comes
// evenly from every way.
fn gathered_diffuse(g: Gathered, n: vec3<f32>, wrap: f32) -> vec3<f32> {
    let along = length(g.way);
    let l = g.way / max(along, 1e-4);
    let n_l = clamp((dot(n, l) + wrap) / (1.0 + wrap), 0.0, 1.0);
    return g.light * mix((1.0 + wrap) * 0.25, n_l, clamp(along, 0.0, 1.0));
}

// What `light` throws on `world`: towards it (unit), and the irradiance there (0 out of reach).
struct LightAt {
    l: vec3<f32>,
    irradiance: vec3<f32>,
};

fn light_at(light: LocalLight, world: vec3<f32>) -> LightAt {
    var out: LightAt;
    let to = light.position.xyz - world;
    let d2 = dot(to, to);
    let r = light.position.w;
    if (d2 >= r * r) {
        return out;
    }
    out.l = to * inverseSqrt(max(d2, 1e-6));
    var e = light.color.rgb * point_falloff(d2, r);
    if (light.axis.w > -1.5) {
        let t = clamp((dot(-out.l, light.axis.xyz) - light.axis.w) * light.extra.x, 0.0, 1.0);
        e = e * (t * t);
    }
    if (light.color.w > 0.5) {
        e = e * paper_shape(-out.l);
    }
    out.irradiance = e;
    return out;
}

// What a surface of `color` glowing `e` (its emissive) gives at this hour: lamps' glow (`e` at
// least 1, data/lights.blood) is unlit by day and comes up as the evening does, but a lamp lit at every
// hour (`always`: a room's, data/instance.blood `Instance.always_lit`) glows as brightly by day; screens
// and windows (below 1) glow brighter and warmer by night, lit from inside by a lamp.
const LAMP_DAY_GLOW: f32 = 0.12;
const WINDOW_NIGHT_GLOW: f32 = 3.0;
const WINDOW_NIGHT_TINT: vec3<f32> = vec3<f32>(1.0, 0.5, 0.18);

fn glow_now(color: vec3<f32>, e: f32, always: bool) -> vec3<f32> {
    let hour = scene.point_info.y;
    if (e >= 1.0) {
        return color * (e * select(mix(LAMP_DAY_GLOW, 1.0, hour), 1.0, always));
    }
    return color * mix(vec3<f32>(1.0), WINDOW_NIGHT_TINT * WINDOW_NIGHT_GLOW, hour) * e;
}

// ---- veil -----------------------------------------------------------------------------------------

// A cloud the camera stands in: what lies `distance` metres away is mostly the cloud's colour,
// lit by the sky, the sun through it and the local lights in it.
fn veil_light() -> vec3<f32> {
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let sky = sh_irradiance(up);
    let grey = vec3<f32>(dot(sky, vec3<f32>(0.2126, 0.7152, 0.0722)));
    let lit = mix(sky, grey, 0.6) * 0.9 + scene.sun_color.rgb * 0.06 + point_diffuse(view.eye.xyz, up, 1.0) * PI * 0.5;
    return scene.veil.rgb * lit;
}

fn apply_veil(color: vec3<f32>, distance: f32) -> vec3<f32> {
    if (scene.veil.a <= 0.0) {
        return color;
    }
    return mix(color, veil_light(), veil_opacity(distance));
}

fn veil_opacity(distance: f32) -> f32 {
    return 1.0 - exp(-scene.veil.a * distance);
}

// ---- the sea of cloud ---------------------------------------------------------------------------
// The mist's deck (data/lighting.blood `Deck`): its top seen from above as a sea of cloud. Billows heaped
// up to `scene.deck.y` metres over `scene.deck.x` (world Y), `scene.deck.z` of the broad ones a
// metre, smaller heaps on them; solid under them, sinking away round its clearing
// (`scene.deck_clear`: x, z, radius). What lies under it is hidden, what stands up through it
// rises out of it softly. Lit by the key light (a low sun lights the crowns and lays each billow's
// long shadow over the next), by the sky (cool in the shadows, dimmer down in the troughs) and
// glowing looking towards the light. Seen only from above its crowns: over a surface by
// `apply_fog`, over the sky below the horizon by `sky_under`.

// Steps the ray takes down through the billows' height.
const DECK_STEPS: i32 = 5;
// How far under its height it lies at its clearing (in its relief), and over how many metres from
// the clearing's radius it rises to its full height.
const DECK_SINK: f32 = 3.0;
const DECK_FADE: f32 = 45.0;
// How much of the light it scatters back.
const DECK_ALBEDO: f32 = 0.9;
// How far into it (in its relief, straight down) what stands through it fades from sight.
const DECK_SOFT: f32 = 0.35;
// Where its billows are too far off to tell apart: how high they stand on the whole (in its
// relief), and how much of the key light they let by.
const DECK_MEAN: f32 = 0.4;
const DECK_LIT: f32 = 0.62;

// Two numbers 0..1 for an integer lattice point.
fn deck_hash(p: vec2<f32>) -> vec2<f32> {
    let k = bitcast<vec2<u32>>(vec2<i32>(p));
    let h = pcg(k.x ^ pcg(k.y + 0x9e3779b9u));
    return vec2<f32>(f32(h & 0xffffu), f32(h >> 16u)) / 65535.0;
}

// A field of rounded heaps, a dome to each cell of the lattice (its crown anywhere in the cell, its
// own size and height), the tallest wherever they overlap, met in creases softened a little, as
// cumulus tops are: x its height (0 between heaps, up to about 1 at the tallest crowns), yz its
// gradient per unit of `p`.
fn deck_heaps(p: vec2<f32>) -> vec3<f32> {
    let i = floor(p);
    let f = p - i;
    // The tallest two (value and gradient), for the soft crease between them.
    var best = vec3<f32>(0.0);
    var next = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let o = vec2<f32>(f32(x), f32(y));
            let h = deck_hash(i + o);
            let to = f - (o + h);
            let size = 0.45 + 0.55 * fract(h.x * 7.31 + h.y * 3.17);
            let r2 = size * size;
            let q = 1.0 - dot(to, to) / r2;
            let tall = size * (0.6 + 0.4 * h.y);
            // A dome rounded off into its foot (no rim of its own where it meets the next).
            let s = sqrt(max(q, 0.0));
            let v = s * s * s * tall;
            let g = -3.0 * s * tall * to / r2;
            if (v > best.x) {
                next = best;
                best = vec3<f32>(v, g);
            } else if (v > next.x) {
                next = vec3<f32>(v, g);
            }
        }
    }
    // A soft maximum: where two heaps meet nearly as high, the crease between them fills a little.
    let k = 0.12;
    let m = max(k - (best.x - next.x), 0.0) / k;
    return vec3<f32>(best.x + m * m * k * 0.25, mix(best.yz, (best.yz + next.yz) * 0.5, m * 0.5));
}

// The billows at `xz` (world): x how high, 0..1 of the relief; yz the gradient per metre. `fine`
// 0..1: how much of the smallest heaps there is (fading where a pixel is wider than they are).
// Broad swells carry the heaps, the smallest heaped on the heaps' crowns (cauliflower), the troughs
// between swells smooth.
fn deck_field(xz: vec2<f32>, fine: f32) -> vec3<f32> {
    let k = scene.deck.z;
    let p = xz * k;
    let a = deck_heaps(p * 0.31 + vec2<f32>(3.1, 7.7));
    let b = deck_heaps(p + vec2<f32>(a.x * 0.6, 0.0));
    // The heaps ride the swells: tallest on their crowns.
    let ride = 0.35 + 0.65 * a.x;
    var v = a.x * 0.62 + b.x * 0.3 * ride;
    var g = a.yz * (0.62 * 0.31) + b.yz * (0.3 * ride) + a.yz * (0.31 * 0.65 * 0.3 * b.x);
    if (fine > 0.0) {
        let c = deck_heaps(p * 2.7 + vec2<f32>(11.3, 5.9));
        v = v + c.x * 0.1 * fine * ride;
        g = g + c.yz * (0.1 * 2.7 * fine * ride);
    }
    return vec3<f32>(v, g * k);
}

// How much of the deck stands at `xz`: 1 in the open, sinking to 0 at its clearing's radius.
fn deck_stands(xz: vec2<f32>) -> f32 {
    let c = scene.deck_clear;
    if (c.z <= 0.0) {
        return 1.0;
    }
    return smoothstep(c.z, c.z + DECK_FADE, distance(xz, c.xy));
}

// The deck's top at `xz` (world Y) where its billows are `v` high.
fn deck_top(xz: vec2<f32>, v: f32) -> f32 {
    let s = deck_stands(xz);
    return scene.deck.x + scene.deck.y * (v * s - DECK_SINK * (1.0 - s));
}

// Where the ray from the eye towards `world` meets the deck's top (w: 1 if it does), and how
// much of what lies at `world` it hides (`cover`), with how much of its smallest heaps a pixel
// there sees (`fine`) and how much of the broad ones' relief (`broad`).
struct DeckMeet {
    at: vec4<f32>,
    cover: f32,
    fine: f32,
    broad: f32,
};

// Marched down through the billows' height in `DECK_STEPS` on the broad heaps, the crossing found
// between the last two steps on all of them. Nothing for a surface over the crowns, an eye under
// them, or a ray that never leaves the clearing (it is round: an eye and a surface both in it).
fn deck_meet(world: vec3<f32>) -> DeckMeet {
    var out: DeckMeet;
    out.at = vec4<f32>(world, 0.0);
    out.cover = 0.0;
    out.fine = 0.0;
    out.broad = 0.0;
    let eye = view.eye.xyz;
    let crowns = scene.deck.x + scene.deck.y;
    if (scene.deck.w <= 0.0 || world.y >= crowns || eye.y <= crowns) {
        return out;
    }
    let c = scene.deck_clear;
    if (c.z > 0.0 && distance(eye.xz, c.xy) < c.z && distance(world.xz, c.xy) < c.z) {
        return out;
    }
    let to = world - eye;
    let reach = length(to);
    let d = to / reach;
    let down = -d.y;
    let lowest = scene.deck.x - DECK_SINK * scene.deck.y;
    // Where the ray comes down past the crowns, past the billows' feet out in the open, and past the
    // lowest the deck lies, sunk at its clearing's edge (never past the surface).
    let t0 = (eye.y - crowns) / down;
    let t_feet = min((eye.y - scene.deck.x) / down, reach);
    let t_low = min((eye.y - lowest) / down, reach);
    // A pixel's width a metre away, and how much of the smallest heaps one sees where the ray
    // enters the billows.
    let pixel = 2.0 * view.viewport.w / max(view.viewport.y, 1.0);
    let fine = 1.0 - smoothstep(0.25, 0.6, t0 * pixel * scene.deck.z * 2.7);
    // Far off a pixel spans many heaps, all the more seen along the deck: there it lies level, at
    // their mean, rather than sparkle.
    let broad = 1.0 - smoothstep(0.2, 1.4, t0 * pixel * scene.deck.z / sqrt(max(down, 0.002)));
    var t_before = t0;
    var gap_before = 0.0;
    var t_hit = -1.0;
    // Through the billows in `DECK_STEPS`, then on in two down to where it lies lowest.
    for (var k = 1; k <= DECK_STEPS + 2; k = k + 1) {
        let t = select(mix(t_feet, t_low, f32(k - DECK_STEPS) * 0.5), mix(t0, t_feet, f32(k) / f32(DECK_STEPS)), k <= DECK_STEPS);
        let p = eye + d * t;
        let gap = p.y - deck_top(p.xz, mix(DECK_MEAN, deck_field(p.xz, 0.0).x, broad));
        if (gap < 0.0) {
            t_hit = mix(t_before, t, gap_before / max(gap_before - gap, 1e-4));
            break;
        }
        t_before = t;
        gap_before = gap;
    }
    if (t_hit < 0.0) {
        return out;
    }
    // Once more on all the heaps, from the crossing found.
    let p = eye + d * t_hit;
    let gap = p.y - deck_top(p.xz, mix(DECK_MEAN, deck_field(p.xz, fine).x, broad));
    t_hit = clamp(t_hit + gap / max(down, 0.05) * 0.5, t0, t_low);
    out.at = vec4<f32>(eye + d * t_hit, 1.0);
    out.cover = 1.0 - exp(-(reach - t_hit) * down / max(DECK_SOFT * scene.deck.y, 0.1));
    out.fine = fine;
    out.broad = broad;
    return out;
}

// The light the deck's top at `at` sends towards the eye along `d`, `broad` of its relief told
// apart there.
fn deck_light(at: vec3<f32>, d: vec3<f32>, fine: f32, broad: f32) -> vec3<f32> {
    let f = mix(vec3<f32>(DECK_MEAN, 0.0, 0.0), deck_field(at.xz, fine), broad);
    let relief = scene.deck.y * deck_stands(at.xz);
    let n = normalize(vec3<f32>(-f.y * relief, 1.0, -f.z * relief));
    let l = scene.sun_dir.xyz;
    // Its own shadow: the billows between it and the light standing over the line to it.
    let size = 1.0 / scene.deck.z;
    var lit = 1.0;
    for (var k = 1; k <= 2; k = k + 1) {
        let p = at + l * (size * 0.2 * f32(k * k));
        let over = deck_top(p.xz, deck_field(p.xz, 0.0).x) - p.y;
        lit = min(lit, 1.0 - 0.85 * smoothstep(0.0, 0.3 * scene.deck.y, over));
    }
    lit = mix(DECK_LIT, lit, broad) * smoothstep(-0.05, 0.05, l.y);
    let wrap = clamp((dot(n, l) + 0.25) / 1.25, 0.0, 1.0);
    // Down in the troughs it sees less of the sky.
    let sky = sh_irradiance(n) * mix(0.35, 1.0, clamp(f.x * 1.3, 0.0, 1.0));
    let key = scene.sun_color.rgb * (wrap * lit / PI);
    // Looking towards the light, light through its crowns' thin edges (their silver lining).
    let edge = 1.0 - clamp(n.y, 0.0, 1.0);
    let glow = scene.sun_color.rgb * (phase_hg(dot(d, l), 0.7) * (0.2 + 0.6 * edge) * lit);
    return DECK_ALBEDO * (key + sky) + glow;
}

// The sky below the horizon seen from over the deck, where nothing else is drawn: the deck, far
// off, under the air (`apply_fog`). Whether there is any that way.
fn deck_under(d: vec3<f32>) -> bool {
    return scene.deck.w > 0.0 && d.y < -1e-4 && view.eye.y > scene.deck.x + scene.deck.y;
}

fn sky_under(d: vec3<f32>) -> vec3<f32> {
    let lowest = scene.deck.x - DECK_SINK * scene.deck.y;
    let far = view.eye.xyz + d * ((view.eye.y - lowest) / -d.y + 1.0);
    return apply_fog(vec3<f32>(0.0), far);
}

// The air between the eye and `world`: haze (fine particles, scattering blue more than red, thinning
// slowly with height: distant ridges turn bluer and lighter) and mist (thick low down in valleys
// and over lakes, thinning fast upwards, grey-white, glowing towards the sun). The scene's fog
// holds the mist (`fog`) and the haze's density (`horizon.w`).
const HAZE_FALLOFF: f32 = 0.004;

// Optical depth along a ray from the eye through `to`, of a density `density · exp(-falloff ·
// (y - base))`.
fn optical_depth(to: vec3<f32>, distance: f32, density: f32, base: f32, falloff: f32) -> f32 {
    let eye_y = view.eye.y;
    let k = falloff * to.y;
    // The density's exponent at both ends, clamped alike, so a camera far above the fog (tools'
    // aerial views) cannot overflow it.
    let at_eye = clamp(-falloff * (eye_y - base), -40.0, 10.0);
    let at_end = clamp(-falloff * (eye_y + to.y - base), -40.0, 10.0);
    let along = select((exp(at_eye) - exp(at_end)) / k, exp(at_eye) * (1.0 - 0.5 * k), abs(k) < 1e-3);
    return density * distance * max(along, 0.0);
}

struct Fog {
    color: vec3<f32>,
    // The mean over RGB. Only the grass shader reads this, for its single interpolated opacity.
    transmittance: f32,
};

fn fog_mix(fog: Fog, light: vec3<f32>, opacity: f32) -> Fog {
    return Fog(mix(fog.color, light, opacity), fog.transmittance * (1.0 - opacity));
}

// Aerial perspective and the fraction of the original colour that reaches the eye. Grass uses
// both to interpolate fog per vertex. High can read the atmosphere tables and volumetric light.
// The sea of cloud (`scene.deck`) over a surface that lies under its top stands in front of it:
// the air is then in front of the deck.
fn fog_at(surface: vec3<f32>, at: vec3<f32>) -> Fog {
    var color = surface;
    var world = at;
    var covered = 0.0;
    if (scene.deck.w > 0.0) {
        let deck = deck_meet(at);
        if (deck.at.w > 0.0) {
            color = mix(color, deck_light(deck.at.xyz, normalize(at - view.eye.xyz), deck.fine, deck.broad), deck.cover);
            world = deck.at.xyz;
            covered = deck.cover;
        }
    }
    let to = world - view.eye.xyz;
    let distance = length(to);
    var fog = Fog(color, 1.0);
    let haze = scene.horizon.w;
    let mist = scene.fog.x;
    if (air_drawn()) {
        fog = air_fog(color, world, to, distance);
    } else if (haze > 0.0 || mist > 0.0) {
        let d = to / max(distance, 1e-4);
        // The haze's light is the sky's at the horizon in that direction.
        let air = sky_radiance(normalize(vec3<f32>(d.x, max(d.y, 0.0) * 0.5 + 0.02, d.z)), false);
        let haze_depth = optical_depth(to, distance, haze, 0.0, HAZE_FALLOFF);
        let haze_left = exp(-haze_depth * vec3<f32>(0.62, 0.85, 1.25));
        let transmittance = dot(haze_left, vec3<f32>(1.0 / 3.0));
        fog = Fog(color * haze_left + air * (vec3<f32>(1.0) - haze_left), transmittance);
        let mist_depth = optical_depth(to, distance, mist, scene.fog.y, scene.fog.z);
        if (mist_depth > 0.0) {
            let glow = scene.sun_color.rgb * phase_hg(dot(d, scene.sun_dir.xyz), 0.6) * scene.fog.w;
            let grey = vec3<f32>(dot(air, vec3<f32>(0.2126, 0.7152, 0.0722)));
            let mist_color = mix(air, grey, 0.45) * 0.95 + glow;
            fog = fog_mix(fog, mist_color, 1.0 - exp(-mist_depth));
        }
    }
    if (scene.veil.a > 0.0) {
        fog = fog_mix(fog, veil_light(), veil_opacity(distance));
    }
    fog.transmittance = fog.transmittance * (1.0 - covered);
    return fog;
}

fn apply_fog(color: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    return fog_at(color, world).color;
}

// Roughness widened by how fast the normal changes across the pixel: no sparkling highlights on
// small curved shapes (Tokuyoshi & Kaplanyan). Call in uniform control flow.
fn specular_aa(n: vec3<f32>, roughness: f32) -> f32 {
    let dx = dpdx(n);
    let dy = dpdy(n);
    let variance = 0.25 * (dot(dx, dx) + dot(dy, dy));
    let kernel = min(2.0 * variance, 0.18);
    let a = roughness * roughness;
    return sqrt(sqrt(clamp(a * a + kernel, 0.0, 1.0)));
}

// The fine grain of a surface that is drawn with none of its own (`Settings.surface_detail`):
// smudges a few decimetres across worn smoother or duller, and grain down to a few millimetres
// leaning the normal. `p` is the point on the thing itself (so the grain moves with it), `footprint`
// how much of it a pixel covers, `relief` how much of the grain it has. Laid out in one plane seen
// aslant from every axis: no seams where a surface turns, and one lookup a level.
struct Grain {
    n: vec3<f32>,
    roughness: f32,
    tone: f32,
};

fn surface_grain(p: vec3<f32>, n: vec3<f32>, roughness: f32, footprint: f32, relief: f32) -> Grain {
    if (scene.detail.z < 0.5) {
        return Grain(n, roughness, 1.0);
    }
    let across = vec3<f32>(0.83, 0.31, -0.46);
    let along = vec3<f32>(0.11, 0.74, 0.66);
    let q = vec2<f32>(dot(p, across), dot(p, along));
    let smudge = fbm_seen(q * 2.7, 3, footprint * 2.7);
    var leans = n;
    var fine = 0.0;
    if (relief > 0.0) {
        let g = fbm_d(q * 46.0 + 3.7, 3, footprint * 46.0);
        fine = g.x;
        let slope = across * g.y + along * g.z;
        leans = normalize(n - (slope - n * dot(n, slope)) * (0.11 * relief));
    }
    // What is smooth shows a smudge more than what is rough anyway.
    let worn = (0.24 * smudge + 0.12 * fine * relief) * (1.0 - 0.6 * roughness);
    return Grain(leans, clamp(roughness + worn, 0.04, 1.0), 1.0 + (0.10 * smudge + 0.12 * fine * relief));
}

// Set by the pipelines of what leaves out no fragment (meshes/static_mesh.blood): the discards
// of what dissolves, gives way or hands over are then compiled away. A shader that may discard and
// writes depth is depth-tested only after it has run, so while one is there every hidden surface
// is lit in full and thrown away, whether or not anything ever dissolves.
override SOLID: bool = false;

// Output of the prepass: view-space normal and linear view depth.
// The handover (data/weather.blood `Handover`): over the band scene.look.zw (distance from the eye on the
// ground, metres), what is drawn near (`role` 1) dissolves into its stand-ins (`role` 2) through
// a 4×4 ordered dither, each pixel one or the other. Whether the fragment at `pixel` (`world`)
// is left out; never for role 0, nor without a band.
fn handed_over(pixel: vec2<f32>, world: vec3<f32>, role: u32) -> bool {
    if (SOLID || role == 0u || scene.look.w <= 0.0) {
        return false;
    }
    let share = clamp((length(world.xz - view.eye.xz) - scene.look.z) / max(scene.look.w - scene.look.z, 1e-3), 0.0, 1.0);
    let dither = ordered_dither(pixel);
    return select(dither >= share, dither < share, role == 1u);
}

// A 4×4 ordered dither at `pixel`, 0..1: what everything that dissolves into something else
// dissolves through, so that each pixel shows one of the two.
fn ordered_dither(pixel: vec2<f32>) -> f32 {
    let cell = vec2<u32>(pixel) % vec2<u32>(4u);
    let bayer = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    return (bayer[cell.y * 4u + cell.x] + 0.5) / 16.0;
}

// Whether a static mesh's fragment at `pixel` is left out, `dissolve` of it gone (its instance's
// share, `MeshInstance.dissolved`): what hands a prop over to its impostor (impostor.wgsl).
fn dissolved(pixel: vec2<f32>, dissolve: f32) -> bool {
    return dissolve > 0.0 && ordered_dither(pixel) < dissolve;
}

// What an impostor bake (meshes/impostor.blood) writes instead of light: 0 nothing (lit as always), 1
// albedo, 2 normal, depth and occlusion. Its views say so (the outline width's place, negative).
fn baking() -> u32 {
    return u32(max(-view.viewport.z, 0.0));
}

fn prepass_output(n: vec3<f32>, world: vec3<f32>) -> vec4<f32> {
    let vn = normalize((view.view * vec4<f32>(n, 0.0)).xyz);
    let depth = -(view.view * vec4<f32>(world, 1.0)).z;
    return vec4<f32>(vn, depth);
}

// ---- weather --------------------------------------------------------------------------------------
// What rain, snow and lightning do to what is out in them (light/weather.blood). A surface is out in it
// where nothing stands over it: the shelter map, a top-down depth map of the opaque scene around
// the camera, says what is topmost over each point.

const SNOW_ALBEDO: vec3<f32> = vec3<f32>(0.83, 0.87, 0.93);

// `shelter_open` for a surface facing `n`: judged a little out in front of it (a wall's face by
// the open air beside it, not by its own top) and above it.
fn sky_exposure(world: vec3<f32>, n: vec3<f32>) -> f32 {
    let side = vec3<f32>(n.x, 0.0, n.z) * 0.3;
    return shelter_open(world + side, 0.12);
}

// Rain falling on standing water: rings spreading from drops landing everywhere, many a second.
// The slope they add (d/dx, d/dz).
fn rain_rings(p: vec2<f32>, t: f32) -> vec2<f32> {
    var slope = vec2<f32>(0.0);
    for (var k = 0; k < 3; k = k + 1) {
        let q = p * (2.6 + f32(k) * 1.7) + vec2<f32>(f32(k) * 5.3, f32(k) * 11.9);
        let c = cells(q);
        let phase = fract(t * (0.9 + 0.8 * c.id) + c.id * 7.0);
        let r = length(c.offset);
        let ring = r - phase * 0.85;
        let wave = sin(ring * 34.0) * exp(-ring * ring * 70.0) * (1.0 - phase) * step(r, 0.92);
        slope = slope + (-c.offset / max(r, 1e-3)) * wave * 0.45;
    }
    return slope;
}

// What rain does to something that moves through it (a body, its clothes, its hair): soaked
// darker where `porous`, glossier, as far as it is out in it. No pools and no snow: those lie on
// what stays put.
fn soaked(s_in: Surface, world: vec3<f32>, porous: f32) -> Surface {
    var s = s_in;
    let wetness = scene.weather.z;
    if (wetness <= 0.0) {
        return s;
    }
    let wet = wetness * shelter_open(world, 0.4);
    s.base = s.base * (1.0 - wet * porous * 0.4);
    s.roughness = mix(s.roughness, s.roughness * 0.6, wet);
    return s;
}
