// Effects (data/effects.blood): particles and patches, blended over the scene. Prepended with common.wgsl
// (view, scene, lighting, fog, noise). A billow of smoke is lit as a whole, the scene's light
// gathered at its corners (`ParticleOut.air`), so a layer of it costs its shape, not the
// scene's lighting again for every pixel.
//
// Everything here is premultiplied over-blending of encoded HDR (as water and guides): what a
// fragment returns is `encode_hdr(light) · a` with alpha `a`, so overlapping fire brightens towards
// white-hot without ever overflowing the encoded range.

const TAU: f32 = 6.28318531;

// ---- shared ---------------------------------------------------------------------------------------

// The six corners of a quad (two triangles) from the vertex index: x, y in -1..1.
fn quad_corner(index: u32) -> vec2<f32> {
    let x = select(-1.0, 1.0, index == 1u || index == 2u || index == 4u);
    let y = select(-1.0, 1.0, index == 2u || index == 4u || index == 5u);
    return vec2<f32>(x, y);
}

fn camera_right() -> vec3<f32> {
    return vec3<f32>(view.view[0][0], view.view[1][0], view.view[2][0]);
}

fn camera_up() -> vec3<f32> {
    return vec3<f32>(view.view[0][1], view.view[1][1], view.view[2][1]);
}

fn hash1(a: f32, b: f32) -> f32 {
    return hash2(vec2<i32>(i32(floor(a)), i32(floor(b * 4096.0))));
}

// Light `light` covering `a` of the pixel, through the air in front of it.
fn blend_out(light: vec3<f32>, a: f32, world: vec3<f32>) -> vec4<f32> {
    let alpha = clamp(a, 0.0, 1.0);
    let seen = apply_fog(max(light, vec3<f32>(0.0)), world);
    return vec4<f32>(encode_hdr(seen).rgb * alpha, alpha);
}

// ---- particles --------------------------------------------------------------------------------------

struct ParticleIn {
    @builtin(vertex_index) index: u32,
    @location(0) position_size: vec4<f32>,
    @location(1) color_alpha: vec4<f32>,
    @location(2) axis_spin: vec4<f32>,
    @location(3) kind: u32,
    // emissive, seed, age
    @location(4) light: vec3<f32>,
};

struct ParticleOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    // Across (x) and along / up (y), -1..1 over the quad.
    @location(1) uv: vec2<f32>,
    @location(2) color_alpha: vec4<f32>,
    @location(3) @interpolate(flat) kind: u32,
    @location(4) light: vec3<f32>,
    // The quad's half width and half length in metres.
    @location(5) extent: vec2<f32>,
    // Its in-plane directions in the world (x across, y along), for lighting.
    @location(6) right: vec3<f32>,
    @location(7) up: vec3<f32>,
    // A billow of smoke is lit as a whole: the scene's light gathered at its corners, half way in
    // (rgb the local lights', `Gathered.light`; a the sun's share past the shadow maps and
    // clouds; `air_way` the way the local lights' comes from), not sought again for every pixel.
    @location(8) air: vec4<f32>,
    @location(9) air_way: vec3<f32>,
    // A blaze's own: how far its billows have turned over (radians), and how far it is drawn out
    // down its stream, in the radii of its body.
    @location(10) blaze: vec2<f32>,
};

const FLAME: u32 = 0u;
const SMOKE: u32 = 1u;
const EMBER: u32 = 2u;
const GLOW: u32 = 3u;
const ARC: u32 = 4u;
const DROP: u32 = 5u;
const BUBBLE: u32 = 6u;
const SHARD: u32 = 7u;
const RING: u32 = 8u;
const BOLT: u32 = 9u;
const BLAZE: u32 = 10u;
const FLAT_BIT: u32 = 0x100u;

fn stretched(kind: u32) -> bool {
    return kind == FLAME || kind == EMBER || kind == ARC || kind == DROP || kind == BOLT;
}

// A bolt's quad reaches this many core half widths either side of its straight line: room for
// its zigzag, its branches and its glow.
const BOLT_REACH: f32 = 36.0;

// A blaze's body is this share of its quad's half width across: the rest is room for its billows
// to bulge and its tongues to lick into.
const BLAZE_BODY: f32 = 0.72;

@vertex
fn vs_particle(in: ParticleIn) -> ParticleOut {
    var out: ParticleOut;
    let corner = quad_corner(in.index);
    let kind = in.kind & 0xffu;
    let flat_sprite = (in.kind & FLAT_BIT) != 0u || kind == RING;
    let size = in.position_size.w;
    let p = in.position_size.xyz;
    var world: vec3<f32>;
    var right: vec3<f32>;
    var up: vec3<f32>;
    var extent = vec2<f32>(size, size);
    out.blaze = vec2<f32>(0.0);
    if (stretched(kind)) {
        let axis = in.axis_spin.xyz;
        let len = max(length(axis), 1e-4);
        let dir = axis / len;
        // A flame starts at its root (fading in from it, so where it meets the ground leaves no
        // line); streaks get round caps.
        let before = select(size, size * 0.1, kind == FLAME);
        let after = select(size, 0.0, kind == FLAME || kind == ARC || kind == BOLT);
        let start = p - dir * select(before, 0.0, kind == ARC || kind == BOLT);
        let end = p + axis + dir * after;
        let middle = (start + end) * 0.5;
        let half_len = length(end - start) * 0.5;
        let to_eye = normalize(view.eye.xyz - middle);
        var across = cross(dir, to_eye);
        if (dot(across, across) < 1e-6) {
            across = camera_right();
        }
        across = normalize(across);
        let wide = select(size, size * BOLT_REACH, kind == BOLT);
        world = middle + dir * (corner.y * half_len) + across * (corner.x * wide);
        right = across;
        up = dir;
        extent = vec2<f32>(wide, half_len);
    } else if (kind == BLAZE) {
        // Facing the camera, its long side down its stream as that lies on the picture: round
        // seen along it, a comet seen from its side.
        let a = camera_right();
        let b = camera_up();
        let facing = cross(a, b);
        let stream = in.axis_spin.xyz - facing * dot(in.axis_spin.xyz, facing);
        let len = length(stream);
        if (len > size * 0.02) {
            up = stream / len;
            right = cross(up, facing);
            out.blaze.x = in.axis_spin.w;
        } else {
            let c = cos(in.axis_spin.w);
            let s = sin(in.axis_spin.w);
            right = a * c + b * s;
            up = b * c - a * s;
        }
        let drawn_out = select(0.0, len, len > size * 0.02);
        let half_len = size + drawn_out * 0.5;
        world = p + up * (drawn_out * 0.5 + corner.y * half_len) + right * (corner.x * size);
        extent = vec2<f32>(size, half_len);
        out.blaze.y = drawn_out / (size * BLAZE_BODY);
    } else {
        let c = cos(in.axis_spin.w);
        let s = sin(in.axis_spin.w);
        var a: vec3<f32>;
        var b: vec3<f32>;
        if (flat_sprite) {
            a = vec3<f32>(1.0, 0.0, 0.0);
            b = vec3<f32>(0.0, 0.0, -1.0);
        } else {
            a = camera_right();
            b = camera_up();
        }
        right = a * c + b * s;
        up = b * c - a * s;
        world = p + (right * corner.x + up * corner.y) * size;
        if (flat_sprite) {
            world.y = world.y + 0.02;
        }
    }
    // Pulled a hair towards the camera, so flat ones never fight the ground for depth.
    let to_eye = view.eye.xyz - world;
    let d = max(length(to_eye), 1e-3);
    let pulled = world + to_eye / d * select(0.0, min(0.01 + d * 0.0015, d * 0.5), flat_sprite);
    out.clip = view.view_proj * vec4<f32>(pulled, 1.0);
    out.world = world;
    out.uv = corner;
    out.color_alpha = in.color_alpha;
    out.kind = in.kind;
    out.light = in.light;
    out.extent = extent;
    out.right = right;
    out.up = up;
    out.air = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    out.air_way = vec3<f32>(0.0);
    if (kind == SMOKE) {
        let at = mix(p, world, 0.5);
        let at_depth = max(-(view.view * vec4<f32>(at, 1.0)).z, 1e-3);
        let local = point_gathered(at);
        out.air = vec4<f32>(soft_lamps(local.light), air_shadow(at, at_depth));
        out.air_way = local.way;
    }
    return out;
}

// Fire's colour by temperature (0 cool .. 1 white-hot), around the flame's own colour.
fn fire_ramp(color: vec3<f32>, temp: f32) -> vec3<f32> {
    let ember = color * vec3<f32>(0.6, 0.12, 0.06);
    let body = color;
    let hot = mix(color, vec3<f32>(1.0, 0.7, 0.25), 0.7);
    let core = vec3<f32>(1.0, 0.92, 0.7);
    var c = mix(ember, body, smoothstep(0.05, 0.42, temp));
    c = mix(c, hot, smoothstep(0.45, 0.78, temp));
    return mix(c, core, smoothstep(0.8, 1.0, temp));
}

struct Shade {
    light: vec3<f32>,
    alpha: f32,
};

fn shade_flame(in: ParticleOut) -> Shade {
    let t = scene.wind.z;
    let seed = in.light.y;
    let age = in.light.z;
    let h = clamp((in.uv.y + 1.0) * 0.5, 0.0, 1.0);
    let x = in.uv.x;
    // Turbulence in metres (whatever the sheet's size), rising through it: the sheet splits
    // into tongues that lick up, curl and tear off into flamelets.
    // Small flames (on a body) churn finer than a fire's big sheets.
    let detail = mix(2.4, 5.5, smoothstep(0.45, 0.15, in.extent.x));
    let across = x * in.extent.x * detail;
    let up = h * in.extent.y * 2.0 * detail;
    let speed = (2.6 + seed * 1.4) * detail / 2.4;
    let q = vec2<f32>(across + seed * 19.0, up * 0.7 - t * speed);
    let n1 = fbm(q, effect_octaves(3));
    let n2 = fbm(q * 2.4 + vec2<f32>(3.1, -t * 2.1), effect_octaves(2));
    let curl = noise(vec2<f32>(up * 0.37 - t * 1.3, seed * 7.0)) * 0.5;
    let lean = curl * 0.45 * h * h;
    // A rounded root, full a little above it, tapering to the tips.
    let root_taper = (1.0 - smoothstep(0.0, 0.3, h)) * 0.7 * smoothstep(0.45, 0.2, in.extent.x);
    let body = 1.0 - pow(abs(x - lean), 1.35) * (1.2 + 0.9 * h + root_taper);
    let profile = body * (1.0 - h) * 1.3 - h * 0.12 - age * 0.45;
    let field = profile + n1 * (0.22 + 0.85 * h) + n2 * 0.28 * h;
    // Nothing reaches the quad's sides or top: no straight cut edges.
    let root = smoothstep(0.0, 0.22 + 0.1 * n2, h) * (1.0 - smoothstep(0.7, 1.0, abs(x))) * (1.0 - smoothstep(0.82, 1.0, h));
    let fire = clamp(field * 2.2, 0.0, 1.0) * root;
    let temp = clamp(field * 1.25 * (1.05 - 0.6 * h) + 0.05, 0.0, 1.0) * root;
    let fire_light = fire_ramp(in.color_alpha.rgb, temp) * in.light.x * (0.3 + 2.0 * temp * temp);
    let fire_a = smoothstep(0.0, 0.42, field * 2.2) * root * (0.45 + 0.55 * temp);
    // Soot: where the tongues tear off at the top, dark wisps.
    let soot_a = smoothstep(-0.35, 0.0, field) * (1.0 - smoothstep(0.0, 0.14, field)) * smoothstep(0.3, 0.9, h) * 0.32;
    let soot_light = vec3<f32>(0.03, 0.025, 0.02) * sh_irradiance(vec3<f32>(0.0, 1.0, 0.0));
    var out: Shade;
    let a = fire_a + soot_a * (1.0 - fire_a);
    out.alpha = a;
    out.light = (fire_light * fire_a + soot_light * soot_a * (1.0 - fire_a)) / max(a, 1e-4);
    return out;
}

// A billow: a mass of smoke out of round and turned its own way (its seed's), heaped up and torn by
// noise that churns in place, thinning out to nothing with no outline (light passes as much of it as it
// is thin). Lit round its sunward side, a little darker in its heart and underneath, glowing where it is
// thin against the sun.
fn shade_smoke(in: ParticleOut) -> Shade {
    var out: Shade;
    let r = length(in.uv);
    // The quad's corners hold nothing (the noise never lifts a lobe that far).
    if (r >= 1.0) {
        out.alpha = 0.0;
        out.light = vec3<f32>(0.0);
        return out;
    }
    let t = scene.wind.z;
    let seed = in.light.y;
    let roll = t * (0.06 + 0.04 * seed);
    // Lobes: broad noise turning slowly through the billow, so its outline bulges in rounded arcs
    // and churns in place.
    let p = in.uv * 0.95 + vec2<f32>(seed * 17.0, seed * 31.0);
    let lobes = fbm_d(p + vec2<f32>(roll, -roll * 0.7), effect_octaves(3), 0.0);
    // Wisps: finer noise tearing only at the rim, drifting up.
    let rim = smoothstep(0.3, 0.9, r);
    let wisps = fbm(p * 3.1 - vec2<f32>(0.0, roll * 2.5), effect_octaves(2)) * rim;
    let lie = vec2<f32>(cos(seed * 39.0), sin(seed * 39.0));
    let egg = length(vec2<f32>(dot(in.uv, lie) * 1.22, dot(in.uv, vec2<f32>(-lie.y, lie.x)) * 0.92));
    let shape = max((1.0 - egg) * 1.25 + lobes.x * 0.62 + wisps * 0.3 - 0.08, 0.0) * (1.0 - smoothstep(0.7, 1.0, r));
    let density = 1.0 - exp(-shape * shape * 5.0);
    // The ball's surface facing the camera, bulging with the lobes (their broad slopes only).
    let thick = sqrt(max(1.0 - r * r, 0.0));
    let back = cross(in.right, in.up);
    let normal = normalize(
        in.right * (in.uv.x - lobes.y * 0.28) + in.up * (in.uv.y - lobes.z * 0.28) + back * (thick + 0.15),
    );
    let l = scene.sun_dir.xyz;
    let v = normalize(view.eye.xyz - in.world);
    // The sun's share gathered at its corners (see `ParticleOut.air`).
    let shadow = in.air.a;
    let facing = dot(normal, l);
    let wrap = clamp((facing + 0.6) / 1.6, 0.0, 1.0);
    // Light scattered forward through the thin rim towards the sun (a silver lining).
    let through = phase_hg(dot(-v, l), 0.6) * (1.0 - density) * 2.2;
    // Sunlight sinks into the heart of the billow: the far side from the sun is in its own shade.
    let into = exp(-thick * density * 1.6 * clamp(0.75 - facing, 0.0, 1.5));
    let sun = scene.sun_color.rgb * shadow * (wrap * into * 0.9 + through) / PI;
    let sky = sh_irradiance(normal) * (0.5 + 0.5 * clamp(normal.y * 0.5 + 0.5, 0.0, 1.0));
    let local = gathered_diffuse(Gathered(in.air.rgb, in.air_way), normal, 0.8);
    // Lit from below by the fire it rises from.
    let below = vec3<f32>(1.0, 0.42, 0.12) * in.light.x * clamp(0.6 - normal.y * 0.6, 0.0, 1.0);
    let albedo = in.color_alpha.rgb;
    // Undersides are darker than the tops the sky lights.
    let under = mix(1.0, 0.72 + 0.28 * clamp(normal.y + 0.5, 0.0, 1.0), density);
    out.light = albedo * ((sun + sky) * under + local) + below * albedo;
    out.alpha = density;
    return out;
}

// A blaze's colour by temperature (0 an ember .. 1 white-hot), about the flame's own colour: it
// stays a deep, saturated red and orange until it is very hot.
fn blaze_ramp(color: vec3<f32>, temp: f32) -> vec3<f32> {
    let ember = color * vec3<f32>(0.55, 0.1, 0.05);
    let red = color * vec3<f32>(1.0, 0.45, 0.25);
    let hot = mix(color, vec3<f32>(1.0, 0.72, 0.28), 0.75);
    let core = vec3<f32>(1.0, 0.93, 0.72);
    var c = mix(ember, red, smoothstep(0.08, 0.3, temp));
    c = mix(c, color, smoothstep(0.3, 0.52, temp));
    c = mix(c, hot, smoothstep(0.55, 0.8, temp));
    return mix(c, core, smoothstep(0.82, 1.0, temp));
}

// A billow of fire: a roiling mass of flame that hides what is behind it where it is thick. Lumps
// of heat (yellow, white at its heart) between creases that are darker and redder, a skin of deep
// red, and a ragged rim of soot: it keeps its shape and its contrast against a bright sky. Drawn
// out down its stream it is a comet: round ahead, its billows turning over (`blaze.x`), its skin
// streaming back into tongues that redden, tear off and blacken. Cooling (`age`), its heart dims,
// its lumps crust over with soot and the glow is left in the creases between them, until it is a
// ball of black smoke breaking up.
fn shade_blaze(in: ParticleOut) -> Shade {
    var out: Shade;
    let t = scene.wind.z;
    let seed = in.light.y;
    let age = clamp(in.light.z, 0.0, 1.0);
    let roll = in.blaze.x;
    let tail = in.blaze.y;
    let ratio = in.extent.y / max(in.extent.x, 1e-4);
    // In radii of its body from its head's middle: x across, y down its stream (negative ahead).
    let p = vec2<f32>(in.uv.x, (in.uv.y + 1.0) * ratio - 1.0) / BLAZE_BODY;
    let drawn = tail / (tail + 1.0);
    let behind = max(p.y, 0.0);
    // 0 at its middle, 1 at the end of its tail.
    let s = behind / (1.0 + tail);
    // An egg: round ahead, drawn out behind and narrowing.
    let r = length(vec2<f32>(p.x * (1.0 + 1.5 * drawn * s), min(p.y, 0.0) + s));

    let o = vec2<f32>(seed * 37.1, seed * 91.7) + 7.0;
    let churn = t * (0.35 + 0.25 * seed);
    // Its head's billows turn over with it and churn in place; its skin streams back, drawn out
    // along the stream; where one gives way to the other.
    let cr = cos(roll);
    let sr = sin(roll);
    let ph = vec2<f32>(p.x * cr - p.y * sr, p.x * sr + p.y * cr) + o + vec2<f32>(churn * 0.5, -churn);
    let rate = (2.4 + 1.2 * seed) * drawn;
    let ps = vec2<f32>(p.x, p.y * mix(1.0, 0.5, drawn) - t * rate) + o.yx;
    let k = smoothstep(-0.35, 0.75, p.y) * step(0.01, drawn);
    let warp = fbm_d(ph * 0.8, effect_octaves(2), 0.0).yz * 0.25;
    var big = 0.0;
    if (k < 0.995) {
        big = fbm(ph * 1.25 + warp, effect_octaves(4)) * (1.0 - k);
    }
    if (k > 0.005) {
        big = big + fbm(ps * 1.35 + warp, effect_octaves(4)) * k;
    }
    // What its lumps and its finer flames are laid in: streaming back wherever it is drawn out.
    let q = select(ph, ps, drawn > 0.01) + warp * 1.4;
    // (A bigger one holds more of them: flames are of a size in the world.)
    let fineness = clamp(sqrt(in.extent.x), 0.8, 1.9);
    let fine = fbm(q * (4.6 * fineness) + 3.0, effect_octaves(3));
    let lump = cells(q * (1.45 * fineness) + 11.0 + vec2<f32>(fine, -fine) * 0.16);

    // Its outline: bulging in billows, more ragged down its stream and as it burns out, where it
    // thins from its edges and tears into pieces.
    let ragged = 0.3 + 1.2 * s * drawn + 0.3 * age;
    let d = 1.0 - r + big * ragged + fine * (0.07 + 0.08 * age + 0.35 * s * drawn)
        - 0.45 * age * age - 0.25 * s * drawn;
    let cover = smoothstep(0.0, 0.09 + 0.2 * s * drawn + 0.1 * age, d);
    // Nothing reaches the quad's edges.
    let room = (1.0 - smoothstep(0.86, 1.0, abs(in.uv.x)))
        * (1.0 - smoothstep(1.0 - 0.14 / ratio, 1.0, abs(in.uv.y)));

    // How hot: hotter deeper in from its skin and hottest in its heart; each lump its own heat,
    // round on top, the creases between them darker and redder; cooler down its tail.
    let depth = smoothstep(0.0, 0.7, d);
    let heart = exp(-r * r * 9.0);
    // (Its creases are soft, and here and there they close: flame, not a shell.)
    let seam = smoothstep(-0.3, 0.2, big + fine * 0.5);
    let top = mix(1.0, smoothstep(0.0, 0.34, lump.border), 0.35 + 0.65 * seam) * (1.0 - 0.3 * length(lump.offset));
    let heat = 1.0 - age;
    var temp = (0.14 + 0.3 * depth + 0.72 * heart * heat) * (0.5 + 0.5 * top + 0.3 * (lump.id - 0.5))
        * (0.45 + 0.55 * heat) + fine * 0.09;
    temp = temp - 0.3 * s * drawn;
    // Burning out, soot crusts its lumps over, one after another, and the glow is left in the
    // creases.
    let crust = smoothstep(0.3, 0.8, age + (top - 0.5) * 0.45 + (lump.id - 0.5) * 0.5);
    temp = clamp(temp * (1.0 - 0.92 * crust), 0.0, 1.0);
    let fire_light = blaze_ramp(in.color_alpha.rgb, temp) * in.light.x
        * (0.2 + 1.0 * temp + 14.0 * pow(temp, 6.0));
    // Soot: what its rim and its crust are, lit by the sky, warmed a little by the fire in it.
    let soot_light = vec3<f32>(0.03, 0.026, 0.023) * sh_irradiance(vec3<f32>(0.0, 1.0, 0.0))
        + in.color_alpha.rgb * vec3<f32>(0.5, 0.1, 0.04) * in.light.x * 0.05 * heat;
    let sooty = 1.0 - smoothstep(0.03, 0.2, temp);
    out.light = mix(fire_light, soot_light, sooty);
    // Flame thin enough to see through at its tail's tips; smoke thinning as it breaks up.
    out.alpha = cover * room * (1.0 - 0.35 * s * drawn) * (1.0 - 0.5 * smoothstep(0.75, 1.0, age));
    return out;
}

fn shade_ember(in: ParticleOut) -> Shade {
    var out: Shade;
    // Across: a thin hot line; along: hottest at the head, cooling down its trail.
    let along = clamp((in.uv.y + 1.0) * 0.5, 0.0, 1.0);
    let w = in.uv.x;
    let head = 1.0 - smoothstep(0.0, 1.0, along);
    let i = exp(-w * w * 3.5) * (0.25 + 0.75 * head) * (1.0 - smoothstep(0.85, 1.0, along));
    let flicker = 0.7 + 0.3 * sin(scene.wind.z * 31.0 + in.light.y * 60.0);
    out.light = fire_ramp(in.color_alpha.rgb, 0.3 + 0.5 * head) * in.light.x * flicker * (0.4 + 1.2 * i);
    out.alpha = clamp(i * 1.4, 0.0, 1.0);
    return out;
}

fn shade_glow(in: ParticleOut) -> Shade {
    var out: Shade;
    let r = length(in.uv);
    let i = exp(-r * r * 3.2) * (1.0 - smoothstep(0.75, 1.0, r));
    out.light = in.color_alpha.rgb * in.light.x;
    out.alpha = i * 0.6;
    return out;
}

fn shade_arc(in: ParticleOut, pixel: f32) -> Shade {
    var out: Shade;
    let t = scene.wind.z;
    let seed = in.light.y;
    let s = clamp((in.uv.y + 1.0) * 0.5, 0.0, 1.0);
    let a = in.uv.x;
    // A new path many times a second; now and then it is gone.
    let step_t = floor(t * 21.0 + seed * 9.0);
    let on = step(hash1(step_t, seed), 0.86);
    let envelope = sin(PI * s);
    // Jagged at three scales, pinned at both ends: straight between its kinks, as current runs.
    let roll = step_t * 1.37 + seed * 13.0;
    let offset = (kinked(s * 3.7 + 1.0, roll) * 0.5 + kinked(s * 9.0 + 7.0, roll + 0.31) * 0.26
        + kinked(s * 23.0 + 3.0, roll + 0.57) * 0.11) * envelope;
    // A hair thin, but never thinner than a pixel (then as much fainter).
    let fine = 0.016 + 0.014 * envelope;
    let w_core = max(fine, pixel * 0.75);
    let d = (a - offset);
    let core = exp(-(d * d) / (w_core * w_core)) * (fine / w_core);
    // The light round it, dying out before the quad's sides.
    let sides = max(1.0 - a * a, 0.0);
    let glow = (0.5 / (1.0 + d * d * 60.0) + exp(-(d * d) / 0.4) * 0.12) * sides * sides;
    // A fork off the main bolt over part of its length.
    let fork_from = fract(seed * 7.3 + step_t * 0.37);
    let fork_on = smoothstep(fork_from, fork_from + 0.05, s) * (1.0 - smoothstep(fork_from + 0.25, fork_from + 0.45, s));
    let fork_path = offset + (kinked(s * 2.0, roll + 2.3) * 1.6 + kinked(s * 19.0, roll + 3.1) * 0.5) * (s - fork_from);
    let df = a - fork_path;
    let fork = exp(-(df * df) / (w_core * w_core * 0.6)) * fork_on * 0.8;
    // Both ends fade off, so the bolt never stops at a straight edge.
    let ends = smoothstep(0.0, 0.08, s) * (1.0 - smoothstep(0.92, 1.0, s));
    let i = (core + fork) * on * ends;
    let white = vec3<f32>(0.9, 0.95, 1.0);
    out.light = mix(in.color_alpha.rgb, white, clamp(i, 0.0, 1.0)) * in.light.x * (0.4 + 3.0 * i + glow) * on;
    out.alpha = clamp(i + glow * on * ends, 0.0, 1.0);
    return out;
}

// A jagged run of straight strokes: noise that is linear between its lattice points, so a bolt
// kinks instead of curving. -1..1.
fn kinked(s: f32, seed: f32) -> f32 {
    let i = floor(s);
    let f = s - i;
    let a = hash1(i, seed) * 2.0 - 1.0;
    let b = hash1(i + 1.0, seed) * 2.0 - 1.0;
    return mix(a, b, f);
}

// Where a bolt's channel runs across its quad (in core widths) at `s` (0 at the cloud, 1 where it
// strikes): kinks at three scales, pinned at the strike.
fn bolt_path(s: f32, seed: f32) -> f32 {
    let pin = smoothstep(1.0, 0.82, s) * smoothstep(0.0, 0.06, s) * 0.85 + 0.15 * smoothstep(1.0, 0.9, s);
    let wander = kinked(s * 5.0, seed) * 9.0 + kinked(s * 13.0, seed + 0.31) * 3.6 + kinked(s * 37.0, seed + 0.57) * 1.2;
    return wander * pin;
}

// Branch `k` of a bolt at (`s`, `x`) (see `shade_bolt`): its core and its glow.
fn bolt_branch(k: f32, s: f32, x: f32, seed: f32, core_w: f32) -> vec2<f32> {
    let fork_at = 0.12 + 0.62 * hash1(k * 3.0 + 1.0, seed);
    let reach = 0.12 + 0.22 * hash1(k * 3.0 + 2.0, seed);
    let side = select(-1.0, 1.0, hash1(k * 3.0 + 3.0, seed) > 0.5);
    let along = clamp((s - fork_at) / reach, 0.0, 1.0);
    let on = step(fork_at, s) * step(s, fork_at + reach);
    let out_by = side * along * (8.0 + 10.0 * hash1(k, seed + 0.2)) + kinked(s * 41.0, seed + k) * 1.2 * along;
    let d = x - bolt_path(fork_at, seed) - out_by;
    let fade = (1.0 - along) * (1.0 - along) * on;
    let w = core_w * mix(0.7, 0.35, along);
    return vec2<f32>(exp(-(d * d) / (w * w)), exp(-(d * d) / 25.0) * 0.25) * fade;
}

fn shade_bolt(in: ParticleOut, pixel: f32) -> Shade {
    var out: Shade;
    let seed = in.light.y;
    let age = clamp(in.light.z, 0.0, 1.0);
    // Along it from the cloud (0) to where it strikes (1), and across it in core half widths.
    let s = clamp((in.uv.y + 1.0) * 0.5, 0.0, 1.0);
    let x = in.uv.x * BOLT_REACH;
    // The first stroke, then the return strokes flickering down the same channel, then gone.
    let stroke = floor(age * 11.0);
    let restrike = select(step(hash1(stroke, seed + 0.7), 0.55), 1.0, age < 0.09);
    let life = (1.0 - smoothstep(0.55, 1.0, age)) * restrike * (1.0 - 0.5 * smoothstep(0.0, 0.3, age));
    // (Never thinner than a pixel: a line however far off, not beads.)
    let fine = mix(1.0, 0.6, age);
    let core_w = max(fine, pixel * BOLT_REACH * 0.75);
    let d = x - bolt_path(s, seed);
    var core = exp(-(d * d) / (core_w * core_w));
    // The light round it, dying out before the quad's sides (never cut along them).
    let sides = max(1.0 - in.uv.x * in.uv.x, 0.0);
    var glow = (0.6 / (1.0 + d * d * 0.12) + exp(-(d * d) / 120.0) * 0.12) * sides * sides;
    // Branches: forks off the channel that run out and fade, each its own way.
    let b0 = bolt_branch(0.0, s, x, seed, core_w) * 0.85;
    let b1 = bolt_branch(1.0, s, x, seed, core_w) * 0.55;
    let b2 = bolt_branch(2.0, s, x, seed, core_w) * 0.55;
    let b3 = bolt_branch(3.0, s, x, seed, core_w) * 0.4;
    core = core + b0.x + b1.x + b2.x + b3.x;
    glow = glow + b0.y + b1.y + b2.y + b3.y;
    // The cloud end melts into the cloud.
    let ends = smoothstep(0.0, 0.05, s);
    let i = core * (fine / core_w) * life * ends;
    let white = vec3<f32>(0.96, 0.97, 1.0);
    out.light = (mix(in.color_alpha.rgb, white, clamp(i, 0.0, 1.0)) * (2.0 + 26.0 * i) + in.color_alpha.rgb * glow * 6.0)
        * in.light.x * life * ends;
    out.alpha = clamp(i + glow * life * ends * 0.8, 0.0, 1.0);
    return out;
}

fn shade_drop(in: ParticleOut) -> Shade {
    var out: Shade;
    let along = clamp((in.uv.y + 1.0) * 0.5, 0.0, 1.0);
    let w = in.uv.x;
    let head = 1.0 - smoothstep(0.0, 0.5, along);
    let i = exp(-w * w * 2.5) * (0.35 + 0.65 * head) * (1.0 - smoothstep(0.7, 1.0, along));
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let sky = sh_irradiance(up);
    let glint = exp(-((w + 0.25) * (w + 0.25) + (along - 0.1) * (along - 0.1)) * 40.0);
    out.light = in.color_alpha.rgb * (sky + point_diffuse(in.world, up, 1.0) * PI) * 0.8 + (sky * 1.5 + scene.sun_color.rgb * 0.1) * glint + in.color_alpha.rgb * in.light.x;
    out.alpha = clamp(i * 0.8 + glint, 0.0, 1.0);
    return out;
}

fn shade_bubble(in: ParticleOut) -> Shade {
    var out: Shade;
    let r = length(in.uv);
    let age = in.light.z;
    // Bursting: the film thins, the ring flies apart.
    let burst = smoothstep(0.82, 1.0, age);
    let radius = 0.78 + burst * 0.2;
    let ring = exp(-pow((r - radius) / (0.08 + burst * 0.1), 2.0)) * (1.0 - burst);
    let film = (1.0 - smoothstep(0.7, radius, r)) * 0.18 * (1.0 - burst);
    let hl = exp(-dot(in.uv - vec2<f32>(-0.32, 0.36), in.uv - vec2<f32>(-0.32, 0.36)) * 28.0) * (1.0 - burst);
    let sky = sh_irradiance(vec3<f32>(0.0, 1.0, 0.0));
    out.light = in.color_alpha.rgb * (sky * 0.8 + in.light.x) + sky * hl * 2.0;
    out.alpha = clamp(ring * 0.75 + film + hl, 0.0, 1.0);
    return out;
}

fn shade_shard(in: ParticleOut) -> Shade {
    var out: Shade;
    let x = in.uv.x;
    let y = in.uv.y;
    // A long, faceted crystal: a diamond, pointed at both ends.
    let d = abs(x) * 1.7 + abs(y) * 0.6;
    let inside = 1.0 - smoothstep(0.9, 1.0, d);
    // Each of its four faces turns its own way: light catches some, others look into the ice.
    let back = cross(in.right, in.up);
    let face_n = normalize(back * 0.6 + in.right * select(-0.55, 0.55, x > 0.0) + in.up * select(-0.35, 0.35, y > 0.0));
    let l = scene.sun_dir.xyz;
    let v = normalize(view.eye.xyz - in.world);
    let n_l = clamp(dot(face_n, l), 0.0, 1.0);
    let h = normalize(l + v);
    let spec = pow(clamp(dot(face_n, h), 0.0, 1.0), 60.0);
    let fresnel = pow(1.0 - clamp(dot(face_n, v), 0.0, 1.0), 3.0);
    let ridge = exp(-x * x * 160.0) * 0.5;
    let edge = smoothstep(0.7, 0.95, d) * inside;
    let deep = in.color_alpha.rgb * vec3<f32>(0.18, 0.3, 0.42);
    let pale = mix(in.color_alpha.rgb, vec3<f32>(1.0), 0.5);
    let sky = sh_irradiance(face_n);
    var light = mix(deep, pale, 0.25 + 0.5 * n_l + 0.4 * fresnel) * (sky + scene.sun_color.rgb * n_l * 0.25);
    light = light + scene.sun_color.rgb * spec * 0.8 + sky * (edge * 0.7 + ridge);
    out.light = light + in.color_alpha.rgb * in.light.x;
    out.alpha = inside * (0.38 + 0.3 * fresnel + 0.35 * edge + ridge * 0.5);
    return out;
}

fn shade_ring(in: ParticleOut) -> Shade {
    var out: Shade;
    let r = length(in.uv);
    let age = in.light.z;
    let w = 0.05 + 0.1 * age;
    let i = exp(-pow((r - age) / w, 2.0)) * (1.0 - age);
    let sky = sh_irradiance(vec3<f32>(0.0, 1.0, 0.0));
    out.light = in.color_alpha.rgb * (sky * 0.6 + in.light.x);
    out.alpha = i;
    return out;
}

@fragment
fn fs_particle(in: ParticleOut) -> @location(0) vec4<f32> {
    // How much of the sprite a pixel spans across it (here, in uniform control flow).
    let pixel = fwidth(in.uv.x);
    let kind = in.kind & 0xffu;
    let flat_sprite = (in.kind & FLAT_BIT) != 0u;
    var s: Shade;
    if (kind == FLAME) {
        s = shade_flame(in);
    } else if (kind == SMOKE) {
        s = shade_smoke(in);
    } else if (kind == EMBER) {
        s = shade_ember(in);
    } else if (kind == GLOW) {
        s = shade_glow(in);
    } else if (kind == ARC) {
        s = shade_arc(in, pixel);
    } else if (kind == DROP) {
        s = shade_drop(in);
    } else if (kind == BUBBLE) {
        s = shade_bubble(in);
    } else if (kind == SHARD) {
        s = shade_shard(in);
    } else if (kind == BOLT) {
        s = shade_bolt(in, pixel);
    } else if (kind == BLAZE) {
        s = shade_blaze(in);
    } else {
        s = shade_ring(in);
    }
    // Clouds melt into what they meet; flames and sparks only soften where they cut into it, a
    // billow of fire between the two.
    var softness = min(in.extent.x, 1.2) * 0.7;
    if (kind == BLAZE) {
        softness = softness * 0.4;
    } else if (kind != SMOKE && kind != GLOW) {
        softness = 0.06;
    }
    if (flat_sprite || kind == RING) {
        softness = 0.0;
    }
    var a = s.alpha * in.color_alpha.a;
    if (softness > 0.0) {
        // Where the prepass depth is known (ao.wgsl's `soft_fade`), else all of it.
        a = a * soft_fade(in.clip.xy, -(view.view * vec4<f32>(in.world, 1.0)).z, softness);
    }
    if (a <= 0.002) {
        discard;
    }
    return blend_out(s.light, a, in.world);
}

// ---- patches --------------------------------------------------------------------------------------

struct PatchIn {
    @builtin(vertex_index) index: u32,
    @location(0) center_cell: vec4<f32>,
    @location(1) corners: vec4<f32>,
    @location(2) color_amount: vec4<f32>,
    @location(3) kind: u32,
    @location(4) neighbours: vec2<u32>,
    @location(5) emissive: f32,
};

struct PatchOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    // Where in the neighbourhood, in cells from the centre (-1..1).
    @location(1) local: vec2<f32>,
    @location(2) color_amount: vec4<f32>,
    @location(3) @interpolate(flat) kind: u32,
    @location(4) @interpolate(flat) neighbours: vec2<u32>,
    @location(5) emissive: f32,
    // The ground's normal under it.
    @location(6) normal: vec3<f32>,
};

const WATER: u32 = 0u;
const OIL: u32 = 1u;
const ICE: u32 = 2u;
const VENOM: u32 = 3u;
const EMBERS: u32 = 4u;
const SCORCH: u32 = 5u;
const SNOW: u32 = 6u;
const ELECTRIC_BIT: u32 = 0x100u;
const OVERLAY_BIT: u32 = 0x200u;

@vertex
fn vs_patch(in: PatchIn) -> PatchOut {
    var out: PatchOut;
    var corner = quad_corner(in.index);
    let cell = in.center_cell.w;
    let c = in.corners;
    // The quad reaches half a cell into a neighbour only where that neighbour holds none of the
    // surface (there, its own patch draws).
    let own = in.color_amount.a;
    let side_x = i32(corner.x);
    let side_z = i32(corner.y);
    if (neighbour(in.neighbours, own, side_x, 0) > 0.0) {
        corner.x = corner.x * 0.5;
    }
    if (neighbour(in.neighbours, own, 0, side_z) > 0.0) {
        corner.y = corner.y * 0.5;
    }
    // Corner heights: (-,-) (+,-) (-,+) (+,+).
    let k = vec2<f32>(corner.x * 0.5 + 0.5, corner.y * 0.5 + 0.5);
    let h = mix(mix(c.x, c.y, k.x), mix(c.z, c.w, k.x), k.y);
    let kind = in.kind & 0xffu;
    // Ice stands a little proud of the ground.
    let lift = select(select(0.012, 0.035, kind == ICE), 0.045, kind == SNOW);
    var world = in.center_cell.xyz + vec3<f32>(corner.x * cell, h + lift, corner.y * cell);
    let to_eye = view.eye.xyz - world;
    let d = max(length(to_eye), 1e-3);
    let pulled = world + to_eye / d * min(0.01 + d * 0.0012, d * 0.5);
    out.clip = view.view_proj * vec4<f32>(pulled, 1.0);
    out.world = world;
    out.local = corner;
    out.color_amount = in.color_amount;
    out.kind = in.kind;
    out.neighbours = in.neighbours;
    out.emissive = in.emissive;
    let dx = ((c.y + c.w) - (c.x + c.z)) * 0.5 / (2.0 * cell);
    let dz = ((c.z + c.w) - (c.x + c.y)) * 0.5 / (2.0 * cell);
    out.normal = normalize(vec3<f32>(-dx, 1.0, -dz));
    return out;
}

// How much of the surface neighbouring cell (i, j) (-1..1 each) holds.
fn neighbour(n: vec2<u32>, own: f32, i: i32, j: i32) -> f32 {
    if (i == 0 && j == 0) {
        return own;
    }
    // (-1,-1) (0,-1) (1,-1) (-1,0) (1,0) (-1,1) (0,1) (1,1)
    var k = (j + 1) * 3 + (i + 1);
    if (k > 4) {
        k = k - 1;
    }
    let word = select(n.x, n.y, k >= 4);
    let shift = u32(k % 4) * 8u;
    return f32((word >> shift) & 0xffu) / 255.0;
}

struct Coverage {
    // The smooth field (0..1, 0.5 at the outline) and whether this patch draws this point.
    field: f32,
    own: f32,
};

fn coverage(in: PatchOut) -> Coverage {
    let p = clamp(in.local, vec2<f32>(-1.0), vec2<f32>(1.0));
    let n = in.neighbours;
    let own = in.color_amount.a;
    // Which cell the point is in; a neighbour's own patch draws inside it, and of the patches
    // reaching into an empty cell the horizontal neighbour wins, then the vertical, then the
    // diagonal, so nothing is drawn twice.
    let ni = i32(round(p.x));
    let nj = i32(round(p.y));
    var mine = 1.0;
    if (ni != 0 || nj != 0) {
        if (neighbour(n, own, ni, nj) > 0.0) {
            mine = 0.0;
        } else {
            let qx = select(select(-1, 1, p.x >= 0.0), -ni, ni != 0);
            let qz = select(select(-1, 1, p.y >= 0.0), -nj, nj != 0);
            let h = vec2<i32>(ni + qx, nj);
            let v = vec2<i32>(ni, nj + qz);
            var owner = vec2<i32>(ni + qx, nj + qz);
            if (neighbour(n, own, v.x, v.y) > 0.0) {
                owner = v;
            }
            if (neighbour(n, own, h.x, h.y) > 0.0) {
                owner = h;
            }
            mine = select(0.0, 1.0, owner.x == 0 && owner.y == 0);
        }
    }
    // Bilinear over the cell centres around the point.
    let i0 = clamp(i32(floor(p.x)), -1, 0);
    let j0 = clamp(i32(floor(p.y)), -1, 0);
    let f = clamp(p - vec2<f32>(f32(i0), f32(j0)), vec2<f32>(0.0), vec2<f32>(1.0));
    let a = neighbour(n, own, i0, j0);
    let b = neighbour(n, own, i0 + 1, j0);
    let c = neighbour(n, own, i0, j0 + 1);
    let d = neighbour(n, own, i0 + 1, j0 + 1);
    let s = f * f * (3.0 - 2.0 * f);
    var out: Coverage;
    out.field = mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
    out.own = mine;
    return out;
}

// The thin-film colours of oil (and soap): interference by film thickness.
fn iridescence(thickness: f32) -> vec3<f32> {
    return 0.5 + 0.5 * cos(TAU * (thickness + vec3<f32>(0.0, 0.33, 0.67)));
}

// Expanding rings from scattered drops (dripping, bubbling): the slope they add.
fn ripple_slope(p: vec2<f32>, t: f32, rate: f32) -> vec2<f32> {
    var slope = vec2<f32>(0.0);
    for (var k = 0; k < RIPPLE_RINGS; k = k + 1) {
        let q = p * (1.4 + f32(k) * 0.9) + vec2<f32>(f32(k) * 7.1, f32(k) * 3.3);
        let c = cells(q);
        let phase = fract(t * rate * (0.6 + 0.8 * c.id) + c.id * 9.0);
        let r = length(c.offset);
        let ring = r - phase * 0.9;
        let wave = sin(ring * 38.0) * exp(-ring * ring * 60.0) * (1.0 - phase) * step(0.0, 0.9 - r);
        slope = slope + (-c.offset / max(r, 1e-3)) * wave * 0.35;
    }
    return slope;
}

struct Layer {
    light: vec3<f32>,
    alpha: f32,
};

fn lit(base: vec3<f32>, n: vec3<f32>, roughness: f32, world: vec3<f32>, pixel: vec2<f32>, emissive: vec3<f32>) -> vec3<f32> {
    var s: Surface;
    s.base = base;
    s.n = n;
    s.geometric = vec3<f32>(0.0, 1.0, 0.0);
    s.strand = vec3<f32>(1.0, 0.0, 0.0);
    s.roughness = roughness;
    s.metalness = 0.0;
    s.subsurface = 0.0;
    s.sheen = 0.0;
    s.anisotropy = 0.0;
    s.occlusion = 1.0;
    s.emissive = emissive;
    s.rim = 0.0;
    let depth = -(view.view * vec4<f32>(world, 1.0)).z;
    let hidden = surface_occlusion(pixel, depth);
    let ao = hidden.x;
    let shadow = sun_shadow(world, s.geometric, depth) * hidden.y;
    return shade_surface(s, world, ao, shadow);
}

// A mirror-like film (water, oil) on ground facing `ground_n`, ruffled to `n`.
fn mirror(world: vec3<f32>, n: vec3<f32>, f0: f32) -> vec3<f32> {
    return mirror_glint(world, n, f0, 1.0);
}

fn mirror_glint(world: vec3<f32>, n: vec3<f32>, f0: f32, glints: f32) -> vec3<f32> {
    let v = normalize(view.eye.xyz - world);
    var r = reflect(-v, n);
    r = normalize(vec3<f32>(r.x, abs(r.y) + 0.02, r.z));
    let n_v = clamp(dot(n, v), 1e-3, 1.0);
    let fresnel = f0 + (1.0 - f0) * pow(1.0 - n_v, 5.0);
    let depth = -(view.view * vec4<f32>(world, 1.0)).z;
    let shadow = sun_shadow(world, vec3<f32>(0.0, 1.0, 0.0), depth);
    let l = scene.sun_dir.xyz;
    let h = normalize(l + v);
    let a = 0.012;
    let n_l = clamp(dot(n, l), 0.0, 1.0);
    let glint = d_ggx(clamp(dot(n, h), 0.0, 1.0), a) * v_smith(n_v, n_l, a) * n_l;
    let sun = scene.sun_color.rgb * glint * fresnel * shadow * glints;
    return sky_with_clouds(r, false, 3) * fresnel + sun;
}

fn patch_water(in: PatchOut, field: f32, edge_noise: f32) -> Layer {
    let t = scene.wind.z;
    let p = in.world.xz;
    let drift = scene.carried.xy;
    let ripple = fbm_d(p * 3.1 + drift * 0.35, effect_octaves(3), 0.0).yz * 0.025 + fbm_d(p * 9.0 - drift * 0.6, effect_octaves(2), 0.0).yz * 0.01;
    let drops = ripple_slope(p, t, 0.45) * 0.6;
    // Rain falling into it rings it all over.
    let rain = rain_rings(p, t) * scene.weather.x * shelter_open(in.world, 0.1) * 0.12;
    let slope = ripple + drops + rain;
    let n = normalize(in.normal + vec3<f32>(-slope.x, 0.0, -slope.y));
    let reflection = mirror(in.world, n, 0.03);
    // A thin film over darkened, soaked ground: the body is the wet ground's own dark colour.
    let body = lit(in.color_amount.rgb * 0.35, n, 0.9, in.world, in.clip.xy, vec3<f32>(0.0));
    // Thin and clear at the rim, deeper and darker inside.
    let deep = smoothstep(0.5, 0.95, field + edge_noise);
    var out: Layer;
    out.light = body + reflection * (0.75 + 0.25 * deep);
    out.alpha = mix(0.5, 0.86, deep);
    return out;
}

fn patch_oil(in: PatchOut, field: f32, edge_noise: f32) -> Layer {
    let t = scene.wind.z;
    let p = in.world.xz;
    let slow = fbm_d(p * 1.2 + vec2<f32>(t * 0.05, -t * 0.03), effect_octaves(3), 0.0);
    let n = normalize(in.normal + vec3<f32>(-slow.y, 0.0, -slow.z) * 0.012);
    let v = normalize(view.eye.xyz - in.world);
    let n_v = clamp(dot(n, v), 1e-3, 1.0);
    let thickness = slow.x * 0.8 + fbm(p * 3.7 - vec2<f32>(t * 0.02, 0.0), effect_octaves(3)) * 0.4 + n_v * 1.1;
    // The sheen shows most towards the rim, where the film thins.
    let rim = 1.0 - smoothstep(0.5, 0.95, field + edge_noise);
    let bands = iridescence(thickness);
    let film = mix(vec3<f32>(0.35), bands * 1.5, 0.35 + 0.35 * rim + 0.3 * smoothstep(0.55, 0.85, slow.x * 0.5 + 0.5));
    let reflection = mirror_glint(in.world, n, 0.035, 0.15) * film * 0.45;
    let body = lit(in.color_amount.rgb, n, 0.15, in.world, in.clip.xy, vec3<f32>(0.0));
    // The film's colours swirl over the black even where it reflects little: bands of
    // interference lit by the sky.
    let swirl = smoothstep(0.55, 0.85, fbm(p * 0.9 + vec2<f32>(t * 0.02, t * 0.013), effect_octaves(3)) * 0.5 + 0.5);
    let soft_bands = mix(vec3<f32>(dot(bands, vec3<f32>(0.333))), bands, 0.75);
    let sheen = soft_bands * sh_irradiance(vec3<f32>(0.0, 1.0, 0.0)) * (0.06 * swirl + 0.05 * rim);
    var out: Layer;
    out.light = body + reflection + sheen + film * in.color_amount.rgb * in.emissive;
    out.alpha = 0.94;
    return out;
}

fn patch_ice(in: PatchOut, field: f32, edge_noise: f32) -> Layer {
    let p = in.world.xz;
    let warp = vec2<f32>(fbm(p * 0.9, effect_octaves(2)), fbm(p * 0.9 + vec2<f32>(4.1, 2.7), effect_octaves(2))) * 0.6;
    let crack = cells(p * 1.3 + warp);
    let fine = cells(p * 3.7 + vec2<f32>(3.1, 7.7) - warp);
    // Each plate tilts its own way: light breaks across the facets.
    let tilt = vec2<f32>(hash1(crack.id * 97.0, 1.0), hash1(crack.id * 53.0, 2.0)) - 0.5;
    let n = normalize(in.normal + vec3<f32>(tilt.x, 0.0, tilt.y) * 0.08);
    // Clear, deep ice, frosted in drifts and at its edges, with white fractures.
    let frost = smoothstep(0.42, 0.9, fbm(p * 1.9 + warp, effect_octaves(4)) * 0.5 + 0.5 + (1.0 - smoothstep(0.5, 0.72, field + edge_noise)) * 0.45);
    let lines = (1.0 - smoothstep(0.0, 0.03, crack.border)) * smoothstep(-0.3, 0.2, fbm(p * 2.2, effect_octaves(2)));
    let hairlines = (1.0 - smoothstep(0.0, 0.012, fine.border)) * 0.45;
    let clear = in.color_amount.rgb * vec3<f32>(0.1, 0.2, 0.26);
    var base = mix(clear, vec3<f32>(0.7, 0.8, 0.88), frost * 0.8);
    base = mix(base, vec3<f32>(0.95, 0.98, 1.0), clamp(lines + hairlines, 0.0, 1.0) * 0.75);
    let rough = mix(0.05, 0.6, frost);
    var light = lit(base, n, rough, in.world, in.clip.xy, in.color_amount.rgb * in.emissive);
    // Glints off the facets.
    let v = normalize(view.eye.xyz - in.world);
    let r = reflect(-v, n);
    let sparkle_cell = floor(p * 22.0);
    let sparkle = step(0.9, hash2(vec2<i32>(sparkle_cell))) * pow(max(dot(r, scene.sun_dir.xyz), 0.0), 40.0);
    light = light + scene.sun_color.rgb * sparkle * 0.5 + mirror_glint(in.world, n, 0.02, 0.4) * (1.0 - frost) * 0.7;
    var out: Layer;
    out.light = light;
    // Clear ice shows the ground through it; frost and fractures are white and solid.
    out.alpha = mix(0.6, 0.95, max(frost, clamp(lines + hairlines, 0.0, 1.0)));
    return out;
}

fn patch_venom(in: PatchOut, field: f32, edge_noise: f32) -> Layer {
    let t = scene.wind.z;
    let p = in.world.xz;
    let swirl = fbm_d(p * 1.5 + vec2<f32>(sin(t * 0.3), cos(t * 0.23)) * 0.4, effect_octaves(4), 0.0);
    let bubbles = ripple_slope(p * 1.3, t, 0.8);
    let n = normalize(in.normal + vec3<f32>(-swirl.y, 0.0, -swirl.z) * 0.02 + vec3<f32>(-bubbles.x, 0.0, -bubbles.y));
    let scum = smoothstep(0.1, 0.5, swirl.x + fbm(p * 5.0, effect_octaves(2)) * 0.3);
    let deep = in.color_amount.rgb * vec3<f32>(0.05, 0.05, 0.03);
    let base = mix(deep, in.color_amount.rgb * vec3<f32>(0.35, 0.33, 0.16), scum * 0.4);
    let pulse = 0.7 + 0.3 * sin(t * 1.7 + swirl.x * 6.0);
    // It glows from within along its veins, not all over.
    let veins = 1.0 - smoothstep(0.0, 0.08, abs(fbm(p * 2.6 + vec2<f32>(t * 0.05, 0.0), effect_octaves(3))));
    let glow = in.color_amount.rgb * in.emissive * (0.03 + 0.45 * veins * veins * (1.0 - scum)) * pulse;
    let light = lit(base, n, 0.3, in.world, in.clip.xy, glow) + mirror_glint(in.world, n, 0.03, 0.3) * 0.15;
    var out: Layer;
    out.light = light;
    out.alpha = 0.92;
    return out;
}

fn patch_embers(in: PatchOut, field: f32, edge_noise: f32) -> Layer {
    let t = scene.wind.z;
    let p = in.world.xz;
    let warp = vec2<f32>(fbm(p * 1.1, effect_octaves(2)), fbm(p * 1.1 + vec2<f32>(5.2, 1.3), effect_octaves(2))) * 0.5;
    let plates = cells(p * 1.6 + warp);
    let fine = cells(p * 4.1 - warp * 1.7);
    let ash = fbm(p * 3.3, effect_octaves(4)) * 0.5 + 0.5;
    // Cracks through the char, broken up, each run breathing with its own heat.
    let broken = smoothstep(-0.15, 0.35, fbm(p * 2.9 + vec2<f32>(1.7, 0.0), effect_octaves(2)));
    let crack = (1.0 - smoothstep(0.0, 0.035, plates.border)) * broken
        + (1.0 - smoothstep(0.0, 0.018, fine.border)) * 0.4 * (1.0 - broken);
    let heat = 0.6 + 0.4 * sin(t * (1.6 + plates.id * 2.5) + plates.id * 40.0);
    // Beds of embers: hot, flowing patches.
    let bed = fbm(p * 1.35 + vec2<f32>(t * 0.06, -t * 0.04), effect_octaves(4)) * 0.5 + 0.5;
    let embers = smoothstep(0.5, 0.78, bed);
    let speck = step(0.86, hash2(vec2<i32>(floor(p * 14.0)))) * (0.6 + 0.4 * sin(t * 6.0 + p.x * 9.0));
    let core = clamp(field * 1.6 - 0.55, 0.0, 1.0);
    let glow_amount = clamp((crack * heat * 0.9 + embers * 1.1 + speck * 0.6) * (0.3 + 0.7 * core), 0.0, 1.6) * in.emissive;
    let temp = clamp(0.25 + glow_amount * 0.45, 0.0, 1.0);
    let glow = fire_ramp(in.color_amount.rgb, temp) * glow_amount * 1.8;
    let char_color = mix(vec3<f32>(0.016, 0.013, 0.011), vec3<f32>(0.12, 0.11, 0.1), smoothstep(0.6, 0.9, ash) * 0.6);
    let light = lit(char_color, in.normal, 0.95, in.world, in.clip.xy, glow);
    var out: Layer;
    out.light = light;
    out.alpha = 0.92;
    return out;
}

fn patch_scorch(in: PatchOut, field: f32, edge_noise: f32) -> Layer {
    let t = scene.wind.z;
    let p = in.world.xz;
    let ash = fbm(p * 2.7, effect_octaves(4)) * 0.5 + 0.5;
    let flecks = smoothstep(0.62, 0.75, fbm(p * 11.0, effect_octaves(2)) * 0.5 + 0.5);
    let soot = mix(vec3<f32>(0.022, 0.018, 0.015), vec3<f32>(0.2, 0.19, 0.18), smoothstep(0.5, 0.9, ash) * 0.55 + flecks * 0.25);
    // The last embers: specks that glow and fade.
    let speck = cells(p * 6.0);
    let alive = step(0.82, speck.id) * (1.0 - smoothstep(0.0, 0.12, length(speck.offset)));
    let breath = 0.6 + 0.4 * sin(t * (1.5 + speck.id * 2.0) + speck.id * 30.0);
    let glow = fire_ramp(vec3<f32>(1.0, 0.3, 0.05), 0.35) * alive * breath * in.emissive * 3.0;
    let light = lit(soot, in.normal, 0.97, in.world, in.clip.xy, glow);
    // Soft, smudged edges.
    let inner = smoothstep(0.5, 0.85, field + edge_noise);
    var out: Layer;
    out.light = light;
    out.alpha = 0.55 + 0.4 * inner;
    return out;
}

// A drift of snow: soft, bright, mounded at its heart and thinning to its feathered edge, finely
// sparkling in the sun, ice-blue where it is shaded.
fn patch_snow(in: PatchOut, field: f32, edge_noise: f32) -> Layer {
    let p = in.world.xz;
    let heart = smoothstep(0.5, 1.0, field + edge_noise * 0.5);
    // Wind-sculpted ripples and lumps, steeper towards the heart where it lies deep.
    let lumps = fbm_d(p * 1.2 + vec2<f32>(3.1, 0.7), effect_octaves(3), 0.0);
    let ripples = fbm_d(vec2<f32>(p.x * 4.5 + p.y * 1.5, p.y * 1.2), effect_octaves(2), 0.0);
    let slope = lumps.yz * 0.05 + ripples.yz * 0.012 * heart;
    let n = normalize(in.normal + vec3<f32>(-slope.x, 0.0, -slope.y));
    let tone = 0.94 + 0.06 * lumps.x;
    let base = mix(SNOW_ALBEDO * vec3<f32>(0.9, 0.95, 1.04), SNOW_ALBEDO, heart) * tone;
    var light = lit(base, n, 0.7, in.world, in.clip.xy, vec3<f32>(0.0));
    // Light under the surface: shaded snow glows a cold blue rather than going grey.
    let sky = sh_irradiance(vec3<f32>(0.0, 1.0, 0.0));
    light = light + sky * vec3<f32>(0.05, 0.09, 0.16) * (0.4 + 0.6 * heart);
    let v = normalize(view.eye.xyz - in.world);
    let cell = vec2<i32>(floor(p * 40.0));
    let facet = normalize(vec3<f32>(hash2(cell) - 0.5, 1.3, hash2(cell + vec2<i32>(9, 2)) - 0.5));
    let h = normalize(scene.sun_dir.xyz + v);
    let glint = pow(clamp(dot(facet, h), 0.0, 1.0), 700.0) * step(0.75, hash2(cell + vec2<i32>(3, 30)));
    let depth = -(view.view * vec4<f32>(in.world, 1.0)).z;
    light = light + scene.sun_color.rgb * glint * 0.8 * (1.0 - smoothstep(5.0, 20.0, depth)) * sun_shadow(in.world, n, depth);
    var out: Layer;
    out.light = light;
    out.alpha = mix(0.62, 0.98, heart);
    return out;
}

// Current crawling over a surface: bright jagged filaments that jump, and a glow.
fn electric(in: PatchOut) -> Layer {
    let t = scene.wind.z;
    let p = in.world.xz;
    let step_t = floor(t * 18.0);
    let jump = vec2<f32>(hash1(step_t, 0.3), hash1(step_t, 0.7)) * 40.0;
    let a = fbm(p * 1.6 + jump, effect_octaves(4));
    let b = fbm(p * 3.4 - jump * 0.7, effect_octaves(3));
    let line_a = 1.0 - smoothstep(0.0, 0.035, abs(a));
    let line_b = (1.0 - smoothstep(0.0, 0.02, abs(b))) * 0.6;
    let flicker = 0.55 + 0.45 * hash1(step_t, 0.11);
    let i = (line_a + line_b) * flicker;
    let tint = in.color_amount.rgb;
    var out: Layer;
    out.light = mix(tint, vec3<f32>(0.92, 0.97, 1.0), i) * in.emissive * (0.25 + 4.0 * i);
    out.alpha = clamp(0.18 + i, 0.0, 1.0);
    return out;
}

@fragment
fn fs_patch(in: PatchOut) -> @location(0) vec4<f32> {
    let kind = in.kind & 0xffu;
    let c = coverage(in);
    let p = in.world.xz;
    // A ragged outline: noise moves the edge in and out by up to a third of a cell.
    let edge_noise = fbm(p * 2.4 + vec2<f32>(f32(kind) * 3.7, 0.0), effect_octaves(3)) * 0.32 + fbm(p * 8.0, effect_octaves(2)) * 0.1;
    let f = c.field + edge_noise;
    let aa = max(fwidth(f), 1e-3);
    // Snow thins out to nothing over a wide feathered edge; the rest end on an outline.
    let inside = select(smoothstep(0.5 - aa, 0.5 + aa, f), smoothstep(0.34, 0.72, f), kind == SNOW);
    // Another patch draws here, or nothing of this one shows: no shading spent on it.
    let rim_reach = select(select(0.0, 0.2, kind == WATER || kind == VENOM), 0.17, kind == SNOW);
    if (c.own <= 0.0 || f < 0.5 - aa - rim_reach) {
        discard;
    }
    var layer: Layer;
    if (kind == WATER) {
        layer = patch_water(in, c.field, edge_noise);
    } else if (kind == OIL) {
        layer = patch_oil(in, c.field, edge_noise);
    } else if (kind == ICE) {
        layer = patch_ice(in, c.field, edge_noise);
    } else if (kind == VENOM) {
        layer = patch_venom(in, c.field, edge_noise);
    } else if (kind == EMBERS) {
        layer = patch_embers(in, c.field, edge_noise);
    } else if (kind == SNOW) {
        layer = patch_snow(in, c.field, edge_noise);
    } else {
        layer = patch_scorch(in, c.field, edge_noise);
    }
    var light = layer.light;
    var alpha = layer.alpha * inside;
    // Soaked ground around a puddle: a dark, damp rim beyond the water's edge.
    if (kind == WATER || kind == VENOM) {
        let damp = smoothstep(0.3, 0.5, f) * (1.0 - inside);
        let damp_light = lit(in.color_amount.rgb * 0.05, in.normal, 0.6, in.world, in.clip.xy, vec3<f32>(0.0));
        light = mix(damp_light, light, inside);
        alpha = alpha + damp * 0.45;
    }
    if ((in.kind & OVERLAY_BIT) != 0u) {
        light = vec3<f32>(0.0);
        alpha = 0.0;
    }
    if ((in.kind & ELECTRIC_BIT) != 0u) {
        let e = electric(in);
        light = mix(light, e.light, e.alpha);
        alpha = max(alpha, e.alpha * inside);
    }
    alpha = alpha * c.own;
    if (alpha <= 0.002) {
        discard;
    }
    return blend_out(light, alpha, in.world);
}
