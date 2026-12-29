// Blades of ground cover (see meshes/blade_fields.blood): one instance per blade, its strip built here
// from the vertex index: segments up a curved centre line (a quadratic Bézier leaning towards the blade's
// facing, pushed by the wind), two vertices across per step, tapering to one at the tip. Vertex
// indices from 16 on make a far blade with fewer segments. Blades thin out and shrink with
// distance in the order of their rank, are never thinner than about a pixel (the rest of a thin
// blade is coverage: alpha to coverage under MSAA), and are shaded softly: normals rounded across
// the blade and bent towards the sky, darker low down, light through them against the sun.

struct BladeIn {
    @builtin(vertex_index) vertex: u32,
    @location(0) position: vec3<f32>,
    // facing (turns), length / 4 m, width / 0.25 m, bend
    @location(1) shape: vec4<f32>,
    // sqrt of linear RGB; a: occlusion at the base
    @location(2) base: vec4<f32>,
    // sqrt of linear RGB; a: rank in the thinning order
    @location(3) tip: vec4<f32>,
};

struct BladeOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    // Rounded normal across the blade (not yet facing the viewer).
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    // x: how far up the blade (0 base, 1 tip); y: coverage 0..1; z: occlusion; w: cloud light
    @location(3) along: vec4<f32>,
    // rgb: light the air in front adds; a: how much of the blade it hides
    @location(4) fog: vec4<f32>,
    // x: how burnt the grass it stands in is; y: how hot (burning)
    @location(5) burn: vec2<f32>,
};

// Where the grass is burnt or burning (data/effects.blood `Burns`): r burnt, g hot.
@group(0) @binding(5) var burn_map: texture_2d<f32>;

// How burnt (x) and how hot (y) the grass is at world (x, z), bilinear over the map's texels.
fn burn_at(p: vec2<f32>) -> vec2<f32> {
    let size = i32(scene.burns.w);
    if (size <= 0) {
        return vec2<f32>(0.0);
    }
    let q = (p - scene.burns.xy) * scene.burns.z - 0.5;
    let base = vec2<i32>(floor(q));
    let f = q - floor(q);
    var sum = vec2<f32>(0.0);
    for (var k = 0; k < 4; k = k + 1) {
        let o = vec2<i32>(k % 2, k / 2);
        let at = base + o;
        if (at.x >= 0 && at.y >= 0 && at.x < size && at.y < size) {
            let w = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
            sum = sum + textureLoad(burn_map, at, 0).rg * w;
        }
    }
    return sum;
}

// What meshes/blade_fields.blood says for the whole frame. x, y: the fade distances (all stand within
// x, the last is gone by y).
struct BladeParams {
    fade: vec4<f32>,
};

@group(1) @binding(0) var<uniform> blade_params: BladeParams;

const RANK_WINDOW: f32 = 0.12;

// The share of blades still standing at `distance` (meshes/blade_fields.blood `blades_kept`).
fn kept(distance: f32) -> f32 {
    let near = max(blade_params.fade.x, 0.01);
    let end = max(blade_params.fade.y, near + 0.01);
    let mid = (near + end) * 0.5;
    return pow(near / max(distance, near), 1.6) * (1.0 - smoothstep(mid, end, distance));
}

// Where the wind carries a blade's tip, metres sideways per metre of blade (xy): a steady lean,
// gusts rolling across the field, and each blade's own quick flutter; z: how hard the gust
// presses here (0..1), which shows as the sheen of a field bowing in waves.
fn blade_wind(base: vec3<f32>, seed: f32) -> vec3<f32> {
    let velocity = scene.wind.xy;
    let speed = length(velocity);
    let t = scene.wind.z;
    let dir = select(vec2<f32>(1.0, 0.0), velocity / max(speed, 1e-4), speed > 1e-3);
    let side = vec2<f32>(-dir.y, dir.x);
    // Gusts: a noise field drifting downwind, faster than the air near the ground seems to move.
    let heading = kept_heading();
    let drift = base.xz - heading * (t * 1.5) - scene.carried.xy * 0.9;
    let g = noise(drift * vec2<f32>(0.11, 0.11) + vec2<f32>(3.1, 7.7)) * 0.5 + 0.5;
    let gust = g * g * (3.0 - 2.0 * g);
    let swell = 0.5 + 0.5 * sin(dot(base.xz, heading) * 0.45 - t * 1.2 - scene.carried.z * 0.35);
    let push = speed * (0.035 + 0.11 * gust * (0.6 + 0.4 * swell));
    // Each blade rocks back and forth at its own pace, more in gusts.
    let phase = seed * 6.2831;
    let rocked = t * (2.2 + 1.6 * seed) + scene.carried.z * 0.25;
    let rock = sin(rocked + phase) * (0.02 + 0.035 * gust) * min(speed, 6.0);
    let flutter = sin(rocked * 1.7 + phase * 3.1) * 0.012 * min(speed, 6.0);
    let lean = min(push, 0.85);
    return vec3<f32>(dir * (lean + rock) + side * flutter, gust * min(speed / 6.0, 1.0));
}

fn blade_seed(p: vec3<f32>) -> f32 {
    return hash2(vec2<i32>(floor(p.xz * 173.0)));
}

@vertex
fn vs_blade(b: BladeIn) -> BladeOut {
    var out: BladeOut;
    // Which strip: far blades start at vertex 16.
    var index = b.vertex;
    var segments = 5u;
    if (index >= 16u) {
        index = index - 16u;
        segments = 3u;
    }
    let step = index / 2u;
    let t = min(f32(step) / f32(segments), 1.0);
    let across = select(-1.0, 1.0, (index & 1u) == 1u);

    let root = b.position;
    let eye = view.eye.xyz;
    let distance = length(root - eye);
    // Thinning: a blade shrinks away as the share kept passes its rank.
    let share = kept(distance);
    let rank = b.tip.a * (1.0 - RANK_WINDOW);
    let grow = clamp((share - rank) / RANK_WINDOW, 0.0, 1.0);
    let scale = grow * grow * (3.0 - 2.0 * grow);
    // The ones left grow a little wider, so the cover holds as it thins.
    let widen = 1.0 / sqrt(max(share, 0.12));

    let turn = b.shape.x * 6.2831853;
    let facing = vec3<f32>(cos(turn), 0.0, sin(turn));
    let side = vec3<f32>(-facing.z, 0.0, facing.x);
    // Burnt grass is stubble.
    let burn = burn_at(root.xz);
    // Under snow, grass bows and sinks into it.
    let snowed = scene.weather.w;
    let length_m = b.shape.y * 4.0 * scale * (1.0 - 0.8 * burn.x) * (1.0 - 0.3 * snowed);
    let width = b.shape.z * 0.25 * scale * widen;
    let bend = b.shape.w;
    let seed = blade_seed(root);

    // The centre line: up, then over towards the facing, then pushed by the wind; the tip keeps
    // its distance from the root, so a pushed blade bows down rather than stretching.
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let lean = bend * 1.25 + 0.35 * snowed;
    let wind = blade_wind(root, seed);
    let reach = facing * sin(lean) + vec3<f32>(wind.x, 0.0, wind.y) * (0.6 + 0.4 * bend);
    var tip_dir = normalize(up * cos(lean) + reach);
    tip_dir.y = max(tip_dir.y, 0.12);
    tip_dir = normalize(tip_dir);
    // A bent blade's chord is shorter than the blade.
    let chord = length_m * (1.0 - 0.22 * bend * bend);
    let p0 = root;
    let p2 = root + tip_dir * chord;
    let p1 = root + up * chord * (0.55 + 0.1 * bend) + (p2 - root) * vec3<f32>(0.18, 0.0, 0.18);
    let u = 1.0 - t;
    let centre = p0 * (u * u) + p1 * (2.0 * u * t) + p2 * (t * t);
    let tangent = normalize((p1 - p0) * (2.0 * u) + (p2 - p1) * (2.0 * t) + vec3<f32>(0.0, 1e-5, 0.0));

    // Width: nearly full to two thirds up, then to a point. Never thinner than about a pixel:
    // what is left of a thin blade is coverage.
    let taper = select(1.0 - pow(t, 2.2), 0.0, step >= segments);
    let depth = max(-(view.view * vec4<f32>(centre, 1.0)).z, 0.05);
    let pixel = depth * 2.0 * view.viewport.w / view.viewport.y;
    let drawn = max(width, pixel * 1.2);
    let coverage = width / max(drawn, 1e-6);
    let world = centre + side * (across * 0.5 * drawn * taper);

    // The blade's face, rounded across it: the edges turn away.
    let face = normalize(cross(side, tangent));
    out.normal = normalize(face + side * (across * 0.55));
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    let base = b.base.rgb * b.base.rgb;
    let tip = b.tip.rgb * b.tip.rgb;
    // Blades bowed by a gust turn their paler backs up: waves of sheen run over the field.
    out.color = mix(base, tip, smoothstep(0.0, 1.0, t)) * (1.0 + 0.22 * wind.z * t);
    // Charred black, ash grey at the tips.
    let char_color = mix(vec3<f32>(0.012, 0.01, 0.008), vec3<f32>(0.08, 0.075, 0.07), t);
    out.color = mix(out.color, char_color, clamp(burn.x * 1.2, 0.0, 1.0));
    out.burn = burn;
    let occlusion = b.base.a;
    out.along = vec4<f32>(t, select(coverage, 0.0, scale <= 0.0), occlusion, cloud_shadow(root));
    // Interpolate the air's scattered light and a single opacity across these nearby blades.
    let fog = fog_at(vec3<f32>(0.0), world);
    out.fog = vec4<f32>(fog.color, 1.0 - fog.transmittance);
    return out;
}

@fragment
fn fs_blade(in: BladeOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let t = in.along.x;
    let v = normalize(view.eye.xyz - in.world);
    var n = normalize(in.normal);
    // Two-sided: the side we see faces us.
    n = select(-n, n, dot(n, v) >= 0.0);
    let up = vec3<f32>(0.0, 1.0, 0.0);
    // A field shades as a mass more than as single blades: normals lean towards the sky.
    let shading_n = normalize(mix(n, up, 0.45));
    let l = scene.sun_dir.xyz;
    let depth = -(view.view * vec4<f32>(in.world, 1.0)).z;
    let shadow = map_shadow(in.world, up, depth, true) * in.along.w;
    let ao = screen_ao(in.clip.xy, depth);
    // Darker in towards the ground, where the blades shade each other, and under crowns.
    let self_shade = mix(0.42, 1.0, smoothstep(0.0, 0.8, t));
    let open = in.along.z;
    var albedo = in.color;
    // The weather on it: wet blades darker and glossier; snow lying on them, deeper towards the
    // tips (what shows above the snow), as far as they are out in it.
    let exposed = select(1.0, shelter_open(in.world, 0.1), scene.weather.z > 0.0 || scene.weather.w > 0.0);
    let wet = scene.weather.z * exposed;
    albedo = albedo * (1.0 - 0.3 * wet);
    let drift = noise(in.world.xz * 1.3) * 0.5 + 0.5;
    let snowed = smoothstep(0.25, 0.65, scene.weather.w * exposed * (0.55 + 0.45 * drift)) * smoothstep(0.05, 0.85, t);
    albedo = mix(albedo, SNOW_ALBEDO, snowed);

    let n_l = dot(shading_n, l);
    let wrap = clamp((n_l + 0.35) / 1.35, 0.0, 1.0);
    let sun = scene.sun_color.rgb * shadow;
    var color = albedo / PI * wrap * sun * mix(0.45, 1.0, self_shade);
    // Sky light: the blades around hide less of the sky than they shade the sun.
    color = color + albedo * ambient_light(probe_at(in.world, up), shading_n) * mix(0.6, 1.0, self_shade) * open * ao;
    // Fires and sparks nearby.
    color = color + albedo * point_diffuse(in.world, shading_n, 0.6) * mix(0.5, 1.0, self_shade);
    // A waxy sheen at grazing angles towards the light.
    let h = normalize(l + v);
    let n_h = clamp(dot(n, h), 0.0, 1.0);
    let n_v = clamp(abs(dot(n, v)), 1e-3, 1.0);
    let a = mix(0.32, 0.12, wet);
    let spec = d_ggx(n_h, a) * v_smith(n_v, clamp(dot(n, l), 0.0, 1.0), a) * clamp(dot(n, l), 0.0, 1.0);
    color = color + sun * spec * mix(0.04, 0.12, wet) * self_shade;
    // Light through the blade, seen against the sun.
    let through = pow(clamp(dot(-v, l), 0.0, 1.0), 3.0);
    let back = clamp(-dot(n, l), 0.0, 1.0) * 0.35;
    color = color + albedo * vec3<f32>(1.0, 1.15, 0.55) * sun * (0.75 * through + back) * (0.25 + 0.75 * t);

    // Burning blades glow, hottest at their tips, flickering.
    if (in.burn.y > 0.0) {
        let flicker = 0.65 + 0.35 * sin(scene.wind.z * 17.0 + in.world.x * 13.0 + in.world.z * 7.0);
        color = color + vec3<f32>(1.0, 0.33, 0.06) * in.burn.y * (0.6 + 5.0 * t * t) * flicker;
    }
    color = color * (1.0 - in.fog.a) + in.fog.rgb;
    let out = encode_hdr(color);
    let coverage = in.along.y;
    if (coverage < scene.wind.w * 0.5) {
        discard;
    }
    return vec4<f32>(out.rgb, coverage);
}
