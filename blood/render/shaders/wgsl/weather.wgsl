// Rain and snow falling around the camera (light/weather.blood), prepended with common.wgsl. No buffers:
// each streak or flake is an instance, its place, size and fall hashed from its index. They lie in
// nested boxes round the camera (the nearest densest), each box a
// tile of the world that repeats: a drop falls through the world at its own place and speed,
// carried by the wind, and wraps around the camera at the box's edges, where it has faded out,
// so nothing moves with the camera and nothing pops. Under anything overhead (the shelter map)
// nothing falls. Premultiplied over-blending of encoded HDR, like the effects.

struct FallOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    // Across (x) and along (y), -1..1 over the quad.
    @location(1) uv: vec2<f32>,
    // x: how much of it shows (coverage and fades); y: its seed; z: how big a glint it may have.
    @location(2) shade: vec3<f32>,
};

// The six corners of a quad (two triangles): x, y in -1..1.
fn fall_corner(index: u32) -> vec2<f32> {
    let x = select(-1.0, 1.0, index == 1u || index == 2u || index == 4u);
    let y = select(-1.0, 1.0, index == 2u || index == 4u || index == 5u);
    return vec2<f32>(x, y);
}

// 0..1, the `k`th number of instance `i`.
fn fall_hash(i: u32, k: u32) -> f32 {
    return f32(pcg(i * 7u + k * 0x9e3779b9u + pcg(k + 0x68e31da4u)) >> 8u) * (1.0 / 16777216.0);
}

// `x` moved by whole `span`s to lie within half a span of `centre`.
fn wrap_round(x: f32, centre: f32, span: f32) -> f32 {
    return centre + (fract((x - centre) / span + 0.5) - 0.5) * span;
}

// How far in a box of `span` metres a point `d` (horizontally) from the camera may be before it
// fades out: well inside the box's edge, so wrapping is never seen.
fn box_fade(d: f32, span: f32) -> f32 {
    return 1.0 - smoothstep(span * 0.3, span * 0.48, d);
}

// The size of a pixel `depth` metres away, metres.
fn pixel_at(depth: f32) -> f32 {
    return max(depth, 0.05) * 2.0 * view.viewport.w / view.viewport.y;
}

// Light `light` covering `a` of the pixel, through the air in front of it.
fn fall_out(light: vec3<f32>, a: f32, world: vec3<f32>) -> vec4<f32> {
    let alpha = clamp(a, 0.0, 1.0);
    let seen = apply_fog(max(light, vec3<f32>(0.0)), world);
    return vec4<f32>(encode_hdr(seen).rgb * alpha, alpha);
}

// ---- rain ---------------------------------------------------------------------------------------

const RAIN_FALL: f32 = 8.5;
// How long a drop's streak is, in seconds of its fall: a film camera's shutter, so a forearm long; and
// the most of its distance from the eye it may be, so that by the lens too it stays a streak in the
// picture and never a line across it.
const RAIN_EXPOSURE: f32 = 0.032;
const RAIN_LONG: f32 = 0.11;
// A streak's width, metres: a drop's.
const RAIN_WIDTH: f32 = 0.0022;
// One in so many of the drops is seen landing instead: the crown it throws up off whatever is under it.
const RAIN_LANDS: u32 = 8u;
// How far round the eye they are seen landing, and how high above and below it, metres.
const RAIN_LANDS_REACH: f32 = 13.0;
const RAIN_LANDS_TALL: f32 = 9.0;

// Where the open sky ends under (`x`, `z`), within `RAIN_LANDS_TALL` of the eye's height: the topmost
// surface there, sought by halves in the shelter map.
fn rain_ground(x: f32, z: f32) -> f32 {
    var high = view.eye.y + RAIN_LANDS_TALL;
    var low = view.eye.y - RAIN_LANDS_TALL;
    for (var i = 0; i < 9; i = i + 1) {
        let mid = (high + low) * 0.5;
        if (shelter_open(vec3<f32>(x, mid, z), 0.0) > 0.5) {
            high = mid;
        } else {
            low = mid;
        }
    }
    return high;
}

// A drop landing: a crown of water a few centimetres across thrown up off what it hit and gone in a
// tenth of a second, somewhere else each time.
fn rain_landing(corner: vec2<f32>, instance: u32) -> FallOut {
    var out: FallOut;
    let eye = view.eye.xyz;
    let cycle = scene.wind.z * (3.6 + 2.0 * fall_hash(instance, 3u)) + fall_hash(instance, 4u) * 7.0;
    let turn = u32(floor(cycle)) + instance * 131u;
    let age = fract(cycle) * 2.0;
    let span = RAIN_LANDS_REACH * 2.0;
    let x = wrap_round(fall_hash(turn, 0u) * span, eye.x, span);
    let z = wrap_round(fall_hash(turn, 1u) * span, eye.z, span);
    let size = 0.02 + 0.03 * fall_hash(turn, 2u);
    var at = vec3<f32>(x, eye.y, z);
    let far = length(at.xz - eye.xz);
    out.shade = vec3<f32>(0.0, age, 1.0);
    out.uv = corner;
    out.world = at;
    out.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0);
    if (age >= 1.0 || far > RAIN_LANDS_REACH || scene.weather2.y < 0.5) {
        return out;
    }
    at.y = rain_ground(x, z);
    if (abs(at.y - eye.y) > RAIN_LANDS_TALL * 0.98) {
        return out;
    }
    let right = vec3<f32>(view.view[0][0], view.view[1][0], view.view[2][0]);
    let wide = size * (0.6 + 1.4 * age);
    let tall = size * 2.6 * age * (1.0 - age) * 2.6 + 0.004;
    let pixel = pixel_at(max(-(view.view * vec4<f32>(at, 1.0)).z, 0.0));
    let drawn = vec2<f32>(max(wide, pixel), max(tall, pixel));
    let world = at + right * (corner.x * drawn.x) + vec3<f32>(0.0, (corner.y * 0.5 + 0.5) * drawn.y + 0.004, 0.0);
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    let there = (wide * tall) / (drawn.x * drawn.y);
    out.shade.x = sqrt(there) * (1.0 - age) * (1.0 - smoothstep(0.5, 1.0, far / RAIN_LANDS_REACH));
    return out;
}

@vertex
fn vs_rain(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> FallOut {
    var out: FallOut;
    let corner = fall_corner(vertex);
    if (instance % RAIN_LANDS == RAIN_LANDS - 1u) {
        return rain_landing(corner, instance);
    }
    let t = scene.wind.z;
    let eye = view.eye.xyz;
    // Four depths of it, each a box round the camera: a few drops right by the lens, most a few steps
    // off (where a downpour is seen), the rest far, where it is a sheen in the air.
    let layer = instance % RAIN_LANDS;
    let span = select(select(select(48.0, 26.0, layer < 6u), 13.0, layer < 4u), 6.0, layer == 0u);
    let tall = min(span * 1.3, 24.0);
    let speed = RAIN_FALL * (0.8 + 0.4 * fall_hash(instance, 3u));
    // Drops fall with the air: the wind carries them, gusting a little each its own way.
    let gust = 0.75 + 0.5 * fall_hash(instance, 4u);
    let velocity = vec3<f32>(scene.wind.x * gust, -speed, scene.wind.y * gust);
    let start = vec3<f32>(fall_hash(instance, 0u) * span, fall_hash(instance, 1u) * tall, fall_hash(instance, 2u) * span);
    let moved = start + vec3<f32>(scene.carried.x * gust, -speed * t, scene.carried.y * gust);
    let head = vec3<f32>(
        wrap_round(moved.x, eye.x, span),
        wrap_round(moved.y, eye.y + tall * 0.1, tall),
        wrap_round(moved.z, eye.z, span),
    );
    let away = length(head - eye);
    // Its streak: short, no two as long.
    let exposure = min(RAIN_EXPOSURE, RAIN_LONG * away / speed);
    let tail = head - velocity * (exposure * (0.6 + 0.8 * fall_hash(instance, 6u)));
    // Fading out at the box's edges, the top and bottom of the fall, and right at the eye.
    let flat_d = length(head.xz - eye.xz);
    let fall_y = (head.y - (eye.y + tall * 0.1)) / tall;
    let ends = 1.0 - smoothstep(0.38, 0.5, abs(fall_y));
    let depth = max(-(view.view * vec4<f32>(head, 1.0)).z, 0.0);
    let near = smoothstep(0.5, 2.0, away);
    // A big drop or a fine one, and about a pixel wide at least: thinner than that it shows as less.
    let width = RAIN_WIDTH * (0.6 + 0.9 * fall_hash(instance, 7u));
    let drawn = max(width, pixel_at(depth));
    let coverage = pow(width / drawn, 0.6);
    // A ribbon from the head up to the tail, facing the eye.
    let axis = tail - head;
    let len = max(length(axis), 1e-4);
    let dir = axis / len;
    var across = cross(dir, normalize(eye - head));
    if (dot(across, across) < 1e-8) {
        across = vec3<f32>(1.0, 0.0, 0.0);
    }
    across = normalize(across);
    let along = corner.y * 0.5 + 0.5;
    let world = head + axis * along + across * (corner.x * drawn * 0.5);
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.uv = corner;
    out.shade = vec3<f32>(coverage * box_fade(flat_d, span) * ends * near, fall_hash(instance, 5u), 0.0);
    return out;
}

@fragment
fn fs_rain(in: FallOut) -> @location(0) vec4<f32> {
    var a = in.shade.x;
    let s = in.uv.y * 0.5 + 0.5;
    if (in.shade.z > 0.5) {
        // A crown: thin walls leaning out from where the drop hit, breaking into drops at their rim.
        let wall = abs(in.uv.x) - (0.25 + 0.55 * s);
        a = a * 0.6 * exp(-wall * wall * 16.0) * (1.0 - s * s);
    } else {
        // Under a roof, nothing falls. Round across, tapering at both ends, brightest near its head.
        let across = exp(-in.uv.x * in.uv.x * 2.2);
        let taper = smoothstep(0.0, 0.2, s) * (1.0 - smoothstep(0.35, 1.0, s));
        a = a * 0.95 * across * taper * shelter_open(in.world, 0.0);
    }
    if (a <= 0.002) {
        discard;
    }
    // A drop is a lens: it shows the sky round it, more of it seen against the light, a glint of
    // the sun when it hangs between the eye and the sun, and every fire and flash near it.
    let v = normalize(view.eye.xyz - in.world);
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let sky = sh_irradiance(up) * 1.3 + sh_irradiance(-v) * 0.5;
    let toward_sun = phase_hg(dot(-v, scene.sun_dir.xyz), 0.75);
    let sun = scene.sun_color.rgb * toward_sun * 0.18 * cloud_shadow(in.world);
    let lights = point_diffuse(in.world, v, 1.0) * PI * 1.6;
    let light = (sky + sun + lights) * (0.75 + 0.5 * fract(in.shade.y));
    return fall_out(light, a, in.world);
}

// ---- snow ---------------------------------------------------------------------------------------

const SNOW_FALL: f32 = 1.05;
const SNOW_DROP: f32 = 16.0;

@vertex
fn vs_snow(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> FallOut {
    var out: FallOut;
    let corner = fall_corner(vertex);
    let t = scene.wind.z;
    let eye = view.eye.xyz;
    let layer = instance % 4u;
    let span = select(select(40.0, 20.0, layer == 1u || layer == 2u), 9.0, layer == 0u);
    let seed = fall_hash(instance, 5u);
    let speed = SNOW_FALL * (0.6 + 0.8 * fall_hash(instance, 3u));
    // Flakes ride the air: carried by the wind, and swaying and spiralling as they fall.
    let start = vec3<f32>(fall_hash(instance, 0u) * span, fall_hash(instance, 1u) * SNOW_DROP, fall_hash(instance, 2u) * span);
    let rate = 0.6 + 0.9 * fall_hash(instance, 4u);
    let reach = 0.25 + 0.45 * fall_hash(instance, 6u);
    let sway = vec3<f32>(sin(t * rate + seed * 6.2831), 0.0, cos(t * rate * 0.83 + seed * 4.1)) * reach
        + vec3<f32>(0.0, sin(t * rate * 1.7 + seed * 9.0) * 0.08, 0.0);
    let moved = start + vec3<f32>(scene.carried.x, -speed * t, scene.carried.y) + sway;
    let centre = vec3<f32>(
        wrap_round(moved.x, eye.x, span),
        wrap_round(moved.y, eye.y + SNOW_DROP * 0.15, SNOW_DROP),
        wrap_round(moved.z, eye.z, span),
    );
    let flat_d = length(centre.xz - eye.xz);
    let fall_y = (centre.y - (eye.y + SNOW_DROP * 0.15)) / SNOW_DROP;
    let ends = 1.0 - smoothstep(0.38, 0.5, abs(fall_y));
    let depth = max(-(view.view * vec4<f32>(centre, 1.0)).z, 0.0);
    let near = smoothstep(0.35, 1.3, length(centre - eye));
    let radius = 0.016 + 0.022 * fall_hash(instance, 7u);
    let pixel = pixel_at(depth);
    let drawn = max(radius, pixel * 1.2);
    let coverage = (radius / drawn) * (radius / drawn);
    let right = vec3<f32>(view.view[0][0], view.view[1][0], view.view[2][0]);
    let up = vec3<f32>(view.view[0][1], view.view[1][1], view.view[2][1]);
    // Each flake tumbles: its outline turns.
    let spin = t * (1.0 + 2.0 * seed) + seed * 40.0;
    let c = cos(spin);
    let s = sin(spin);
    let a = right * c + up * s;
    let b = up * c - right * s;
    let world = centre + (a * corner.x + b * corner.y) * drawn;
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.uv = corner;
    let far = 1.0 - smoothstep(14.0, 32.0, depth) * 0.5;
    // Only flakes near enough to be seen as flakes may glint.
    let glints = 1.0 - smoothstep(4.0, 12.0, depth);
    out.shade = vec3<f32>(coverage * box_fade(flat_d, span) * ends * near * far, seed, glints);
    return out;
}

@fragment
fn fs_snow(in: FallOut) -> @location(0) vec4<f32> {
    let open = shelter_open(in.world, 0.0);
    // A soft flake: a bright core in a feathery rim, a little irregular.
    let r = length(in.uv);
    let lobes = 1.0 + 0.06 * sin(atan2(in.uv.y, in.uv.x) * 6.0 + in.shade.y * 20.0);
    let body = 1.0 - smoothstep(0.35, 1.0, r * lobes);
    let core = exp(-r * r * 6.0);
    let a = (body * 0.75 + core * 0.25) * in.shade.x * open;
    if (a <= 0.002) {
        discard;
    }
    let v = normalize(view.eye.xyz - in.world);
    let up = vec3<f32>(0.0, 1.0, 0.0);
    // Ice crystals: lit all round by the sky, the sun through them, the fires near them.
    let sky = sh_irradiance(up) * 0.7 + sh_irradiance(v) * 0.3;
    let sun_through = 0.25 + phase_hg(dot(-v, scene.sun_dir.xyz), 0.55) * 1.5;
    let sun = scene.sun_color.rgb * sun_through * 0.2 * cloud_shadow(in.world);
    let lights = point_diffuse(in.world, v, 1.0) * PI;
    var light = SNOW_ALBEDO * (sky * 1.25 + sun + lights);
    // Now and then a facet catches the sun.
    let glint_at = floor(scene.wind.z * 3.0 + in.shade.y * 50.0);
    let glint = step(0.93, fract(sin(glint_at * 12.9898 + in.shade.y * 78.233) * 43758.5453)) * in.shade.z * core;
    light = light + scene.sun_color.rgb * glint * 0.6 * cloud_shadow(in.world);
    return fall_out(light, a, in.world);
}
