// Water at `High` with screen-space reflections on (water.rs): the static mesh module's water
// drawn over a copy of the opaque scene and its depth pyramid. Three entry points share one
// surface (`water_surface`):
//   fs_water_trace  at the reflections' resolution: the reflected ray marched through the depth
//                   pyramid, what it meets taken from the scene's copy (rgb, weighted by its
//                   trust) and how far to trust it (a; negative where no water shows through the
//                   texel, `NOTHING_TRACED`)
//   fs_water_band   the wet band: what stands just above the waterline darkened, a film of water
//                   on it where the swell laps
//   fs_water_screen the surface itself: the bed seen through it (refracted, absorbed and scattered
//                   with depth, caustics on it), the reflections (the trace where it found
//                   something, the sky where not), sun and lamp glints, foam where something meets
//                   the water
// The water's optics are the frame's (`Lighting::water`), in `water`.

struct WaterParams {
    // rgb: absorption per metre; w: how far the bed seen through shifts per unit of surface slope,
    // metres
    absorption: vec4<f32>,
    // rgb: scattering per metre; w: the caustics' strength
    scattering: vec4<f32>,
    // x: the swell's height, metres; y: its wavelength, metres; z: the wind's ripples, as a share;
    // w: the foam's strength
    waves: vec4<f32>,
    // x: the wet band's height over the waterline, metres; y: how much darker it is; z: how far
    // from the water's own point a wet surface may be, metres; w: how deep the foam reaches, metres
    shore: vec4<f32>,
    // x: the pyramid's top level; y: steps a reflected ray takes at most; z: how far it goes,
    // metres; w: how thick what it meets is taken to be, metres
    trace: vec4<f32>,
    // xy: the pyramid's finest level, texels (the scene's size); zw: the reflections' size
    size: vec4<f32>,
};

@group(1) @binding(0) var<uniform> water: WaterParams;
// 1 / view depth of the opaque scene, its nearest per texel down the levels (water_hiz.wgsl).
@group(1) @binding(1) var water_depth_map: texture_2d<f32>;
// The opaque scene's light, as the scene target holds it (`encode_hdr`).
@group(1) @binding(2) var water_scene: texture_2d<f32>;
// What fs_water_trace found (linear light weighted by its trust, and the trust); a stand-in while
// it is drawn.
@group(1) @binding(3) var water_reflections: texture_2d<f32>;
@group(1) @binding(4) var water_sampler: sampler;
// 1 / view depth of the opaque scene, each pixel's farthest sample (water.rs `farthest`): where the
// water shows in a pixel, what lies under it there.
@group(1) @binding(5) var water_under_map: texture_2d<f32>;

// How thick a ray's hit may be per metre of distance on top of `water.trace.w`.
const TRACE_THICKNESS_GROWTH: f32 = 0.04;
// Shares of the screen at its edges over which what a ray found fades into the sky.
const TRACE_EDGE_FADE: f32 = 0.08;
// Lamps further than this from a point of water add no streak to it, metres.
const LAMP_REACH: f32 = 80.0;
// A lamp's streak: its roughness across and along the way to the eye (stretched, so it runs down
// the water towards the viewer).
const LAMP_ACROSS: f32 = 0.03;
const LAMP_ALONG: f32 = 0.2;
// A lamp's streak as a share of a mirror's glint of it (the lamp's own reflection is the trace's).
const LAMP_STREAK: f32 = 0.2;
// What pierces the water rings it out to this depth of water around it, metres.
const RIPPLE_REACH: f32 = 0.7;
// A texel of the reflections no water shows through (hidden behind what stands before it, or off
// the water's mesh: the pass's clear, water.rs `NOTHING_TRACED`): not traced, and left out of the
// reflections a pixel of water takes from the texels around it.
const NOTHING_TRACED: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, -1.0);
// How far around a pixel of water the texels of the reflections it takes reach, texels: each
// weighted by a tent that far wide, so a reflection traced at half the scene's resolution shows no
// blocks, and rays that hit and miss by turns under the ripples blend into a broken reflection
// rather than a speckle.
const RECONSTRUCT_RADIUS: f32 = 1.5;
// The glints' widening by how much the surface's normal turns across a pixel (geometric specular
// anti-aliasing, after Kaplanyan et al. and Tokuyoshi and Kaplanyan): the screen-space variance of
// a pixel's normals, and the most roughness squared it adds. Without it, ripples finer than a few
// pixels catch the sun in single pixels that flicker on and off as the water moves.
const GLINT_VARIANCE: f32 = 0.25;
const GLINT_SPREAD_MAX: f32 = 0.18;

// The opaque scene's 1 / view depth at pixel `p` (of the scene's size), level `level`.
fn water_scene_k(p: vec2<f32>, level: i32) -> f32 {
    let size = max(vec2<i32>(water.size.xy) >> vec2<u32>(u32(level)), vec2<i32>(1));
    let at = clamp(vec2<i32>(floor(p / f32(1 << u32(level)))), vec2<i32>(0), size - 1);
    return textureLoad(water_depth_map, at, level).r;
}

// The opaque scene's 1 / view depth at pixel `p` (of the scene's size) where the water shows in it:
// what lies under the water (the bed, a pile's foot), not the blade of grass before part of it.
fn water_under_k(p: vec2<f32>) -> f32 {
    let at = clamp(vec2<i32>(floor(p)), vec2<i32>(0), vec2<i32>(water.size.xy) - 1);
    return textureLoad(water_under_map, at, 0).r;
}

// The swell at `p`: height (x) and slope (d/dx, d/dz in yz). A few long waves running with the
// wind, each as fast as deep water carries it.
fn swell(p: vec2<f32>) -> vec3<f32> {
    let height = water.waves.x;
    if (height <= 0.0) {
        return vec3<f32>(0.0);
    }
    let t = scene.wind.z;
    let wind = scene.wind.xy;
    let dir = select(vec2<f32>(0.8, 0.6), wind / max(length(wind), 1e-4), length(wind) > 1e-3);
    let turns = array<f32, 3>(0.0, 0.55, -0.7);
    let lengths = array<f32, 3>(1.0, 0.63, 0.41);
    let shares = array<f32, 3>(0.6, 0.27, 0.13);
    var out = vec3<f32>(0.0);
    for (var i = 0; i < 3; i = i + 1) {
        let c = cos(turns[i]);
        let s = sin(turns[i]);
        let d = vec2<f32>(dir.x * c - dir.y * s, dir.x * s + dir.y * c);
        let k = 2.0 * PI / max(water.waves.y * lengths[i], 0.5);
        let omega = sqrt(9.81 * k);
        let phase = k * dot(d, p) - omega * t + f32(i) * 2.1;
        let a = height * shares[i];
        out = out + vec3<f32>(a * sin(phase), d * (a * k * cos(phase)));
    }
    return out;
}

// How much of the swell a point over water `depth` metres deep carries: some at the shore, where
// it laps, all of it further out.
fn swell_share(depth: f32) -> f32 {
    return 0.35 + 0.65 * smoothstep(0.0, 2.5, depth);
}

// The water's surface: lifted by the swell. `params`: x the depth there, y 1 over the shore (the
// ring round the water's own points) and (out) the water's level there before the swell, z (out)
// the shore's.
@vertex
fn vs_water(raw: MeshIn) -> MeshOut {
    let v = mesh_in(raw);
    var out = mesh_out(v);
    let level = out.world.y;
    out.world.y = level + swell(out.world.xz).x * swell_share(v.params.x);
    out.clip = view.view_proj * vec4<f32>(out.world, 1.0);
    out.params = vec3<f32>(v.params.x, level, v.params.y);
    return out;
}

// The surface's normal at `in` (the wind's ripples, the swell, the rain's rings) and the size of a
// pixel on it, metres.
struct WaterSurface {
    n: vec3<f32>,
    footprint: f32,
};

fn water_surface(in: MeshOut, extra: vec2<f32>) -> WaterSurface {
    let footprint = max(length(fwidth(in.world)), 1e-4);
    let calm = smoothstep(0.0, 1.2, in.params.x) * 0.7 + 0.3;
    let rain = scene.weather.x * shelter_open(in.world, 0.1) * clamp(1.4 - footprint * 6.0, 0.0, 1.0);
    let slope = wave_slope(in.world.xz, footprint, calm) * water.waves.z + swell(in.world.xz).yz * swell_share(in.params.x)
        + rain_rings(in.world.xz, scene.wind.z) * rain * 0.12 + extra;
    var s: WaterSurface;
    s.n = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
    s.footprint = footprint;
    return s;
}

// The reflected ray from `origin` along `dir` marched through the depth pyramid: what it meets
// (linear light) and how far to trust it (0: nothing found).
fn water_trace(origin: vec3<f32>, dir: vec3<f32>) -> vec4<f32> {
    let size = water.size.xy;
    let o_v = (view.view * vec4<f32>(origin, 1.0)).xyz;
    let d_v = (view.view * vec4<f32>(dir, 0.0)).xyz;
    var len = water.trace.z;
    // The far end stays in front of the eye.
    if (d_v.z > 1e-4) {
        len = min(len, (-0.25 - o_v.z) / d_v.z);
    }
    if (len <= 0.0) {
        return vec4<f32>(0.0);
    }
    let c0 = view.view_proj * vec4<f32>(origin, 1.0);
    let c1 = view.view_proj * vec4<f32>(origin + dir * len, 1.0);
    let k0 = 1.0 / c0.w;
    let k1 = 1.0 / c1.w;
    let s0 = (vec2<f32>(c0.x, -c0.y) * k0 * 0.5 + 0.5) * size;
    let s1 = (vec2<f32>(c1.x, -c1.y) * k1 * 0.5 + 0.5) * size;
    let delta = s1 - s0;
    let pixels = max(abs(delta.x), abs(delta.y));
    if (pixels < 1.0) {
        return vec4<f32>(0.0);
    }
    // Where the segment leaves the screen.
    var t_end = 1.0;
    if (delta.x > 1e-5) {
        t_end = min(t_end, (size.x - s0.x) / delta.x);
    } else if (delta.x < -1e-5) {
        t_end = min(t_end, -s0.x / delta.x);
    }
    if (delta.y > 1e-5) {
        t_end = min(t_end, (size.y - s0.y) / delta.y);
    } else if (delta.y < -1e-5) {
        t_end = min(t_end, -s0.y / delta.y);
    }
    let towards = step(vec2<f32>(0.0), delta);
    let top = i32(water.trace.x);
    let steps = i32(water.trace.y);
    var t = 1.5 / pixels;
    var level = 0;
    var found = -1.0;
    var at = s0;
    var left = false;
    for (var i = 0; i < steps; i = i + 1) {
        if (t > t_end) {
            left = true;
            break;
        }
        let scale = f32(1 << u32(level));
        let pos = s0 + delta * t;
        let cell = floor(pos / scale);
        let bound = (cell + towards) * scale;
        let tx = select(1e9, (bound.x - s0.x) / delta.x, abs(delta.x) > 1e-5);
        let ty = select(1e9, (bound.y - s0.y) / delta.y, abs(delta.y) > 1e-5);
        let t_exit = max(min(tx, ty), t + 0.25 / pixels) + 0.01 / pixels;
        let scene_k = water_scene_k(pos, level);
        // The ray's farthest point over this cell.
        let ray_far = min(mix(k0, k1, t), mix(k0, k1, min(t_exit, 1.0)));
        if (ray_far > scene_k) {
            // Wholly in front of everything under the cell: on to the next, at a coarser level.
            t = t_exit;
            level = min(level + 1, top);
            continue;
        }
        if (level > 0) {
            level = level - 1;
            continue;
        }
        // Its far end is at or behind what stands here: met if its near end is in front of it
        // or not beyond its thickness. A ray running away from the eye crosses metres of depth
        // within a pixel, and taken by its far end alone it would pass behind the top of a wall
        // or a pile it meets (the sky's light and the sun's glint in its place).
        let z_scene = 1.0 / max(scene_k, 1e-7);
        let ray_near = max(mix(k0, k1, t), mix(k0, k1, min(t_exit, 1.0)));
        let z_ray = 1.0 / max(ray_near, 1e-7);
        if (z_ray - z_scene < water.trace.w + z_scene * TRACE_THICKNESS_GROWTH) {
            found = t;
            at = pos;
            break;
        }
        // Passing behind something thin: on beyond it.
        t = t_exit;
    }
    // Out of steps still on the screen: what lies where the ray stopped is what it sees, not the
    // sky. Behind something there (the edges of what it passed behind), that is it; in front of
    // everything, it was threading foliage or skimming the top of a wall or a roof, and what lies
    // there is the best guess. The sky's light (and, against the sun, its glint) would outline
    // every post, pile and wall top in the water with bright dashes crawling as the eye moves.
    if (found < 0.0 && !left) {
        found = t;
        at = s0 + delta * t;
    }
    if (found < 0.0) {
        return vec4<f32>(0.0);
    }
    let uv = at / size;
    let edge = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    let facing = d_v.z / max(length(d_v), 1e-4);
    var trust = smoothstep(0.0, TRACE_EDGE_FADE, edge);
    trust = trust * (1.0 - smoothstep(0.25, 0.75, facing));
    trust = trust * (1.0 - smoothstep(0.75, 1.0, found));
    let light = decode_hdr(textureSampleLevel(water_scene, water_sampler, uv, 0.0).rgb);
    return vec4<f32>(light, trust);
}

@fragment
fn fs_water_trace(in: MeshOut) -> @location(0) vec4<f32> {
    let s = water_surface(in, vec2<f32>(0.0));
    let k_water = 1.0 / max(view_depth(in.world), 1e-3);
    // Over the scene's pixels under this texel (the water's own depth differs a little across
    // them).
    let reach = k_water * 1.002 + fwidth(k_water) * 0.5;
    // Traced where the water shows through any of the scene's pixels under this one of the
    // reflections (one at full rate, two by two at half): every pixel of water seen then has its
    // own texel traced, however thin the gap it shows through.
    let rate = max(i32(round(water.size.x / water.size.z)), 1);
    let first = vec2<i32>(floor(in.clip.xy)) * rate;
    var shows = false;
    for (var y = 0; y < rate; y = y + 1) {
        for (var x = 0; x < rate; x = x + 1) {
            shows = shows || water_under_k(vec2<f32>(first + vec2<i32>(x, y)) + 0.5) <= reach;
        }
    }
    if (!shows) {
        return NOTHING_TRACED;
    }
    let v = normalize(view.eye.xyz - in.world);
    var r = reflect(-v, s.n);
    r = normalize(vec3<f32>(r.x, max(r.y, 0.01), r.z));
    let found = water_trace(in.world, r);
    return vec4<f32>(found.rgb * found.a, found.a);
}

// What the reflections found around `pixel` (of the scene's size): their texels within
// `RECONSTRUCT_RADIUS`, each weighted by a tent, those no water showed through left out. Light
// weighted by trust (rgb) and the trust (a); nothing found where no texel around was traced.
fn traced_around(pixel: vec2<f32>) -> vec4<f32> {
    let texels = vec2<i32>(water.size.zw);
    let at = pixel * water.size.zw / water.size.xy - 0.5;
    let centre = vec2<i32>(round(at));
    var sum = vec4<f32>(0.0);
    var weight = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let texel = centre + vec2<i32>(x, y);
            if (any(texel < vec2<i32>(0)) || any(texel >= texels)) {
                continue;
            }
            let found = textureLoad(water_reflections, texel, 0);
            let tent = max(vec2<f32>(0.0), 1.0 - abs(at - vec2<f32>(texel)) / RECONSTRUCT_RADIUS);
            let w = tent.x * tent.y * step(0.0, found.a);
            sum = sum + found * w;
            weight = weight + w;
        }
    }
    if (weight <= 1e-4) {
        return vec4<f32>(0.0);
    }
    return sum / weight;
}

// Where the scene seen through pixel `pixel` lies, on the eye's ray through `world` (a point of
// the water), and how far behind `world` along that ray it is, metres (negative: in front).
struct Behind {
    at: vec3<f32>,
    along: f32,
};

fn behind(world: vec3<f32>, k_scene: f32) -> Behind {
    let to = world - view.eye.xyz;
    let distance = length(to);
    let z_water = max(view_depth(world), 1e-3);
    let z_scene = 1.0 / max(k_scene, 1e-6);
    var b: Behind;
    b.along = (z_scene - z_water) * distance / z_water;
    b.at = world + to / max(distance, 1e-4) * b.along;
    return b;
}

@fragment
fn fs_water_band(in: MeshOut) -> @location(0) vec4<f32> {
    let height = water.shore.x;
    let k = water_scene_k(in.clip.xy, 0);
    let b = behind(in.world, k);
    // Only what stands in front of the water's plane here, just over it, near this point of it.
    let level = in.params.y;
    let over = b.at.y - level;
    let near = 1.0 - smoothstep(water.shore.z * 0.6, water.shore.z, length(b.at.xz - in.world.xz));
    // Faded out towards the mesh's own edge over the shore.
    let inside = 1.0 - clamp(in.params.z, 0.0, 1.0);
    let band = (1.0 - smoothstep(height * 0.5, height, over)) * step(0.0, over) * near * step(b.along, -1e-3) * inside;
    // A film of water where the swell has just run up.
    let lap = swell(b.at.xz).x * swell_share(max(in.params.x, 0.0)) + water.waves.x * 0.6;
    let film = (1.0 - smoothstep(0.0, max(height * 0.25, 0.02), over - lap)) * band;
    let sky = sky_radiance(vec3<f32>(0.0, 1.0, 0.0), false);
    // The film's sheen, through the air in front of it (the darkening keeps the air's light in
    // proportion, as the surface under it had it).
    let air = apply_fog(vec3<f32>(0.0), b.at);
    let dark = clamp(band * water.shore.y + film * 0.1, 0.0, 0.9) * step(1e-4, height);
    let sheen = (apply_fog(sky * 0.05 * film, b.at) - air) + air * dark;
    return vec4<f32>(encode_hdr(max(sheen, vec3<f32>(0.0))).rgb * step(1e-4, height), dark);
}

// Light caught into bright lines on a bed `depth` metres down at `p` by the waves above.
fn caustics(p: vec2<f32>, depth: f32) -> f32 {
    let t = scene.wind.z;
    let warp = vec2<f32>(noise(p * 0.7 + vec2<f32>(t * 0.21, 0.0)), noise(p * 0.7 + vec2<f32>(3.1, t * 0.17)));
    let a = cells(p * 1.3 + warp * 0.6 + vec2<f32>(t * 0.11, t * 0.07));
    let b = cells(p * 1.9 - warp * 0.5 + vec2<f32>(-t * 0.09, t * 0.13) + 7.3);
    // Sharper in the shallows, spread and dimmer deeper down.
    let width = 0.05 + 0.04 * clamp(depth, 0.0, 3.0);
    let lines = (1.0 - smoothstep(0.0, width, a.border)) + (1.0 - smoothstep(0.0, width, b.border));
    return lines * lines * 0.5;
}

// The most of the frame's local lights (lights_high.wgsl's `lights`, the most important first)
// whose glints the water shows.
const LAMP_STREAK_LIGHTS: u32 = 64u;

// The glints of the scene's local lights (lanterns, lit windows, fires) on the water at `world`:
// each a streak running down the water towards the eye. From the frame's whole list rather than
// the surface's cluster: a lamp is seen in the water from well beyond where it lights it. `spread`:
// the roughness squared the normal's turning across the pixel adds (`GLINT_VARIANCE`).
fn lamp_streaks(world: vec3<f32>, n: vec3<f32>, v: vec3<f32>, spread: f32) -> vec3<f32> {
    var color = vec3<f32>(0.0);
    let count = min(u32(light_grid.size.w), LAMP_STREAK_LIGHTS);
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let side = normalize(cross(up, v) + vec3<f32>(1e-4, 0.0, 0.0));
    let along = normalize(cross(side, n));
    let n_v = clamp(dot(n, v), 1e-3, 1.0);
    let across_a = sqrt(LAMP_ACROSS * LAMP_ACROSS + spread);
    let along_a = sqrt(LAMP_ALONG * LAMP_ALONG + spread);
    for (var i = 0u; i < count; i = i + 1u) {
        let light = lights[i];
        let to = light.position.xyz - world;
        let d2 = dot(to, to);
        if (d2 > LAMP_REACH * LAMP_REACH || to.y <= 0.0) {
            continue;
        }
        let l = to * inverseSqrt(max(d2, 1e-6));
        let h = normalize(l + v);
        let x = dot(h, side) / across_a;
        let y = dot(h, along) / along_a;
        let z = dot(h, n);
        let q = x * x + y * y + z * z;
        let d = 1.0 / (PI * across_a * along_a * q * q);
        let f = f_schlick(vec3<f32>(0.02), clamp(dot(l, h), 0.0, 1.0));
        // Fading out towards its reach.
        let fade = 1.0 - smoothstep(0.5, 1.0, sqrt(d2) / LAMP_REACH);
        color = color + light.color.rgb / (d2 + 4.0) * d * f / (4.0 * n_v) * fade * LAMP_STREAK;
    }
    return color;
}

@fragment
fn fs_water_screen(in: MeshOut) -> @location(0) vec4<f32> {
    let pixel = in.clip.xy;
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let k_here = water_under_k(pixel);
    let straight = behind(in.world, k_here);
    let v = normalize(view.eye.xyz - in.world);
    // How deep the water is under this point, as the scene behind it says (piles and hulls too).
    let deep = max(straight.along, 0.0) * max(v.y, 0.05);
    // Rings spreading from what pierces the water: along the way the depth grows.
    let gx = dpdx(deep);
    let gy = dpdy(deep);
    let wx = dpdx(in.world.xz);
    let wy = dpdy(in.world.xz);
    let det = wx.x * wy.y - wx.y * wy.x;
    var grad = vec2<f32>(0.0);
    if (abs(det) > 1e-8) {
        grad = vec2<f32>(gx * wy.y - gy * wx.y, gy * wx.x - gx * wy.x) / det;
    }
    let contact = 1.0 - smoothstep(0.0, RIPPLE_REACH, deep);
    let phase = deep * 28.0 - scene.wind.z * 3.0;
    let rings = grad / max(length(grad), 1e-3) * sin(phase) * contact * 0.06 * step(1e-3, length(grad));
    let s = water_surface(in, rings);
    let n = s.n;
    let dn_x = dpdx(n);
    let dn_y = dpdy(n);
    let spread = min(2.0 * GLINT_VARIANCE * (dot(dn_x, dn_x) + dot(dn_y, dn_y)), GLINT_SPREAD_MAX);
    let n_v = clamp(dot(n, v), 1e-3, 1.0);
    let fresnel = 0.02 + 0.98 * pow(1.0 - n_v, 5.0);
    let distance = view_depth(in.world);
    let shadow = sun_shadow(in.world, up, distance);
    let size = water.size.xy;
    let uv = pixel / size;

    // The bed seen through the surface, bent by its slope (not where that would show what stands
    // in front of the water).
    let shift = vec3<f32>(n.x, 0.0, n.z) * water.absorption.w * clamp(deep, 0.0, 1.5);
    let bent_clip = view.view_proj * vec4<f32>(in.world + shift, 1.0);
    var bent_uv = vec2<f32>(bent_clip.x, -bent_clip.y) / bent_clip.w * 0.5 + 0.5;
    var k_bent = water_under_k(bent_uv * size);
    if (k_bent > 1.0 / max(distance, 1e-3) || any(bent_uv < vec2<f32>(0.0)) || any(bent_uv > vec2<f32>(1.0))) {
        bent_uv = uv;
        k_bent = k_here;
    }
    let bed_seen = behind(in.world, k_bent);
    let path = max(bed_seen.along, 0.0);
    let bed_depth = path * max(v.y, 0.05);
    let bed_light = decode_hdr(textureSampleLevel(water_scene, water_sampler, bent_uv, 0.0).rgb);
    let air = apply_fog(vec3<f32>(0.0), in.world);
    // The bed's own light, without the air in front of it (put back over the water's below).
    let bed = max(bed_light - air, vec3<f32>(0.0));

    // Caustics where the sun reaches the bed.
    let l = scene.sun_dir.xyz;
    let day = smoothstep(0.0, 0.25, l.y);
    var caught = 0.0;
    if (water.scattering.w > 0.0 && day > 0.0 && bed_depth < 6.0) {
        let lit = sun_shadow(bed_seen.at, up, view_depth(bed_seen.at));
        // As much as the key light is of the bed's light (moonlight, under the sky's, casts little).
        let direct = luma(scene.sun_color.rgb) * l.y;
        let share = direct / max(direct + luma(sh_irradiance(up)) * PI, 1e-4);
        caught = caustics(bed_seen.at.xz, bed_depth) * water.scattering.w * lit * day * share * 1.6
            * (1.0 - smoothstep(1.5, 6.0, bed_depth));
    }

    // Absorbed and scattered on the way: down to the bed (the light reaching it) and back up.
    let extinction = water.absorption.rgb + water.scattering.rgb;
    let through = exp(-extinction * (path + bed_depth));
    let lit = sh_irradiance(up) + scene.sun_color.rgb * clamp(l.y, 0.0, 1.0) * shadow * 0.3;
    let albedo = water.scattering.rgb / max(extinction, vec3<f32>(1e-4));
    let scattered = albedo * lit * (vec3<f32>(1.0) - exp(-extinction * path));

    // What the surface reflects: the scene where the trace found it, else the sky.
    var r = reflect(-v, n);
    r = normalize(vec3<f32>(r.x, max(r.y, 0.02), r.z));
    let sky = sky_with_clouds(r, false, 4);
    let traced = traced_around(pixel);
    let reflected = traced.rgb + sky * (1.0 - clamp(traced.a, 0.0, 1.0));
    let h = normalize(l + v);
    // Ripples too fine for the pixel (faded out of the normal by its footprint) and those that
    // turn it across the pixel both roughen the mirror.
    let mirror = 0.008 + 0.03 * clamp(s.footprint * 0.4, 0.0, 1.0);
    let a = sqrt(mirror * mirror + spread);
    let n_l = clamp(dot(n, l), 0.0, 1.0);
    let glint = d_ggx(clamp(dot(n, h), 0.0, 1.0), a) * v_smith(n_v, n_l, a) * n_l;
    // The sun's glint shows only where the reflection shows the sky: where the trace found
    // something along the reflected ray (a house, a bank, a pile), that hides the sun's mirror
    // image as it hides the sky's. Unhidden, the glint lit the reflections of what stands between
    // the water and the sun, and swept on and off across them as the eye moved. A found surface
    // hides it wholly from half trust up: trust fades a reflection into the sky so it ends in no
    // line, and the glint needs only as much of a fade.
    let open = 1.0 - smoothstep(0.0, 0.5, traced.a);
    let sun = scene.sun_color.rgb * glint * f_schlick(vec3<f32>(0.02), clamp(dot(l, h), 0.0, 1.0)) * shadow * open;
    let lamps = lamp_streaks(in.world, n, v, spread);

    // Foam where the water meets the shore and what stands in it, lapping.
    let t = scene.wind.z;
    let foam_noise = fbm(in.world.xz * 1.7 + vec2<f32>(t * 0.1, -t * 0.07), 3) * 0.5 + 0.5;
    let reach = max(water.shore.w, 1e-3);
    let near_edge = 1.0 - smoothstep(0.0, reach, deep);
    let laps = 0.5 + 0.5 * sin(deep / reach * 9.0 - t * 1.6 + foam_noise * 5.0);
    let foam = clamp(water.waves.w * near_edge * smoothstep(0.35, 0.75, foam_noise * 0.6 + laps * 0.55), 0.0, 1.0);

    var surface = reflected * fresnel + scattered * (1.0 - fresnel) + sun + lamps;
    let below = bed * through * (1.0 + caught) * (1.0 - fresnel);
    surface = mix(surface, lit * 0.8, foam);
    let out = apply_fog(surface, in.world) + below * (1.0 - foam);
    return vec4<f32>(encode_hdr(max(out, vec3<f32>(0.0))).rgb, 1.0);
}
