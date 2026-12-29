// Particles (data/particles.blood): soft sprites drawn into the scene after the water, before the guides.
// Prepended with common.wgsl (view, scene, noise, fog, encode_hdr).
//
// Each particle is one instance; its quad (a strip of four) is built here from the vertex index:
// facing the eye (upright on screen) or lying in the plane facing its normal, turned by its spin,
// or stretched along its stretch into a capsule. Its fragment works out the sprite's light and
// how much of the pixel it covers, from its shape alone (no textures), anti-aliased from
// screen-space derivatives and reaching nothing by the quad's edge. Its light is what it gives
// off (its colour, shaded by the sprite alone) and what it reflects (its colour as an albedo, lit
// by the scene: the key light through its shadow maps, the sky's ambient, the local lights), in
// proportion to how much it emits; what it reflects only as much as it is there (its opacity).
// What reflects is soft or small (a puff, a drop), so the scene's light is gathered once a
// corner (half way in from it) and spread over the quad, not sought again for every pixel: the
// key light's share past the shadow maps and clouds, and the local lights as one (`Gathered`);
// the sky's light, the shape's own shading and the key light's angle stay per pixel. A layer
// of smoke over the whole picture then costs its shape, not the scene's lighting again.
// It is laid over the scene premultiplied: `encode_hdr(light) · cover`, with alpha
// `cover · mix(m, 1, opacity)` where `m` is the brightest stored channel of the light it gives
// off (its share of the light, for a puff or a drop: what it reflects is an over-composite).
// Opacity 1 is an over-composite that hides what is behind; at opacity 0 (and for a glow as far as
// it is dim) the light adds to what is behind as a screen in the stored range (`s + d·(1 - s)`):
// about additive while either is dim, and never past the range however many flames are stacked.
// A ripple is laid over the water it lies on as what its slopes change there: the light they
// reflect beyond what flat water does is added (a screen, as above), and where they reflect less
// the water behind is dimmed by that share.

struct ParticleIn {
    @builtin(vertex_index) corner: u32,
    // xyz: centre; w: radius, metres
    @location(0) center: vec4<f32>,
    // rgb: light; a: opacity
    @location(1) color: vec4<f32>,
    @location(2) stretch: vec3<f32>,
    @location(3) sprite: u32,
    // xyz: the plane's normal (zero: face the eye); w: spin, radians
    @location(4) normal: vec4<f32>,
    // x: seed; y: the sprite's parameter; z: how much of its colour it gives off as light
    @location(5) extra: vec3<f32>,
};

struct ParticleOut {
    @builtin(position) clip: vec4<f32>,
    // xy: where in the sprite, in radii from its centre (x along a stretch); z: half the
    // stretch, in radii
    @location(0) local: vec3<f32>,
    // rgb: light; a: opacity
    @location(1) color: vec4<f32>,
    // x: sprite; y: parameter; z: seed; w: how much of it is drawn (thinning close to the eye,
    // spread out when smaller than a pixel)
    @location(2) params: vec4<f32>,
    // In the sprite's frame (x, y across it, z towards the eye): xy, the way up; zw, the sun's
    // direction across it
    @location(3) frame_up_sun: vec4<f32>,
    // x: the sun's direction towards the eye, in the sprite's frame
    @location(4) sun_z: f32,
    // The air in front: what of its light it lets through, and the light it adds (all of it
    // where the particle is opaque).
    @location(5) fog_keep: vec3<f32>,
    @location(6) fog_add: vec3<f32>,
    // The sprite's axes in the world (x and y across it, as `local` measures), and the way to the
    // eye: what the slopes of a ripple reflect.
    @location(7) world_x: vec3<f32>,
    @location(8) world_y: vec3<f32>,
    @location(9) to_eye: vec3<f32>,
    // x: how much of its colour it gives off as light (the rest it reflects); y: its view depth
    // here, metres; z: how far in front of what stands behind it it fades in (0: never faded).
    @location(10) emits_soft: vec3<f32>,
    // What it reflects is lit by, gathered at its corners (a puff's, a drop's): rgb the local
    // lights' (`Gathered.light`), a the key light's share past the shadow maps and clouds...
    @location(11) air: vec4<f32>,
    // ...and the way the local lights' comes from (`Gathered.way`).
    @location(12) air_way: vec3<f32>,
};

const SPRITE_GLOW: u32 = 0u;
const SPRITE_PUFF: u32 = 1u;
const SPRITE_SPARK: u32 = 2u;
const SPRITE_RING: u32 = 3u;
const SPRITE_DROP: u32 = 4u;
const SPRITE_RIPPLE: u32 = 5u;

@vertex
fn vs_particle(in: ParticleIn) -> ParticleOut {
    var out: ParticleOut;
    let corner = vec2<f32>(f32(in.corner & 1u), f32(in.corner >> 1u)) * 2.0 - 1.0;
    let center = in.center.xyz;
    let to_center = center - view.eye.xyz;
    let eye_distance = max(length(to_center), 1e-4);
    let forward = to_center / eye_distance;

    // The plane it lies in, and its axes: the plane facing its normal, or facing the eye and
    // upright on screen (the camera's own up keeps it so even looking straight down).
    let normal = in.normal.xyz;
    let lying = dot(normal, normal) > 1e-12;
    var facing = -forward;
    var right: vec3<f32>;
    if (lying) {
        facing = normalize(normal);
        let helper = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(facing.y) > 0.9);
        right = normalize(cross(helper, facing));
    } else {
        let camera_right = vec3<f32>(view.view[0].x, view.view[1].x, view.view[2].x);
        let camera_up = vec3<f32>(view.view[0].y, view.view[1].y, view.view[2].y);
        let r = cross(forward, camera_up);
        right = normalize(select(camera_right, r, dot(r, r) > 1e-6));
    }
    let up = cross(facing, right);
    let turn = vec2<f32>(cos(in.normal.w), sin(in.normal.w));
    var axis_x = right * turn.x + up * turn.y;
    var axis_y = up * turn.x - right * turn.y;

    // Never narrower than about a pixel: a smaller sprite is spread over it, fainter.
    var size = max(in.center.w, 0.0);
    var streak = 1.0;
    var bright = 1.0;
    if (in.sprite == SPRITE_SPARK && in.extra.x > 0.0) {
        // No two sparks alike: most small, dim and short, a few big, bright and long (its seed's).
        let own = fract(in.extra.x * vec2<f32>(61.7, 97.3));
        let few = own.x * own.x * own.x;
        size = size * mix(0.5, 1.3, few);
        bright = mix(0.45, 1.7, few);
        streak = mix(0.55, 1.45, own.y);
    }
    let depth = max(-(view.view * vec4<f32>(center, 1.0)).z, 1e-3);
    let pixel = 2.0 * depth * view.viewport.w / max(view.viewport.y, 1.0);
    let radius = max(max(size, pixel * 0.9), 1e-5);
    let thin = size / radius;

    // Stretched: the long axis along the stretch as it lies in the plane.
    let along = (in.stretch - facing * dot(in.stretch, facing)) * streak;
    let length_along = length(along);
    var half = 0.0;
    if (length_along > radius * 0.02) {
        axis_x = along / length_along;
        axis_y = cross(facing, axis_x);
        half = length_along * 0.5;
    }
    let reach = half / radius;
    // Spread when thin: over its area if round, over its width if a long streak.
    let spread = thin * mix(thin, 1.0, reach / (reach + 1.0));

    // Pulled towards the eye: a puff resting on the ground is not cut in half by it (lying
    // sprites only enough not to fight what they lie on), and thinning out as the eye comes into
    // it.
    let pull =
        select(min(radius * 0.35, eye_distance * 0.5), min(0.012 + eye_distance * 0.0015, eye_distance * 0.5), lying);
    let near = smoothstep(0.3, 1.3, depth / radius);
    let world = center - forward * pull + axis_x * (corner.x * (radius + half)) + axis_y * (corner.y * radius);
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    out.local = vec3<f32>(corner.x * (1.0 + reach), corner.y, reach);
    out.color = vec4<f32>(in.color.rgb * bright, in.color.a);
    out.params = vec4<f32>(f32(in.sprite), in.extra.y, in.extra.x, spread * near);

    let towards_eye = facing * select(1.0, -1.0, dot(facing, forward) > 0.0);
    let sun = scene.sun_dir.xyz;
    out.frame_up_sun = vec4<f32>(axis_x.y, axis_y.y, dot(sun, axis_x), dot(sun, axis_y));
    out.sun_z = dot(sun, towards_eye);
    out.world_x = axis_x;
    out.world_y = axis_y;
    out.to_eye = view.eye.xyz - world;
    // Soft where it meets what stands behind it (ao.wgsl's `soft_fade`): a puff or a glow melts
    // into the ground over most of its radius, a spark or a drop only where it cuts into it, and
    // what lies in a plane (a ring, a ripple) is laid on its surface and never faded.
    var softness = 0.06;
    if (lying) {
        softness = 0.0;
    } else if (in.sprite == SPRITE_PUFF) {
        softness = min(radius, 1.2) * 0.7;
    } else if (in.sprite == SPRITE_GLOW) {
        softness = min(radius, 1.2) * 0.5;
    }
    out.emits_soft = vec3<f32>(clamp(in.extra.z, 0.0, 1.0), max(-(view.view * vec4<f32>(world, 1.0)).z, 1e-3), softness);

    // Fog is linear in the colour behind it: what it lets through, and what it adds.
    out.fog_add = apply_fog(vec3<f32>(0.0), center);
    out.fog_keep = apply_fog(vec3<f32>(1.0), center) - out.fog_add;

    // What it reflects is lit as a whole: the scene's light gathered here, half way in from the
    // corner (see the top).
    out.air = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    out.air_way = vec3<f32>(0.0);
    if ((in.sprite == SPRITE_PUFF || in.sprite == SPRITE_DROP) && in.extra.z < 1.0) {
        let at = mix(center, world, 0.5);
        let at_depth = max(-(view.view * vec4<f32>(at, 1.0)).z, 1e-3);
        let local = point_gathered(at);
        out.air = vec4<f32>(soft_lamps(local.light), air_shadow(at, at_depth));
        out.air_way = local.way;
    }
    return out;
}

struct Shade {
    // Linear RGB light where the sprite is, lit by itself (what it gives off).
    light: vec3<f32>,
    // How much of the pixel it covers, 0..1.
    cover: f32,
    // Lit by the scene (what it reflects): its surface's normal in the sprite's frame (x, y
    // across it, z towards the eye), the share of the scene's light its folds and its own
    // thickness let reach it, and how much light it lets through from behind (towards the key
    // light, a silver lining).
    normal: vec3<f32>,
    occlusion: f32,
    through: f32,
};

// A shade lit by itself only: the sprite's light, covering `cover`, reflecting nothing.
fn glowing(light: vec3<f32>, cover: f32) -> Shade {
    return Shade(light, cover, vec3<f32>(0.0, 0.0, 1.0), 0.0, 0.0);
}

fn brightest(c: vec3<f32>) -> f32 {
    return max(c.r, max(c.g, c.b));
}

// 1 at the centre easing to 0 (flat) at radius 1.
fn rim_ease(r: f32) -> f32 {
    let e = 1.0 - min(r * r, 1.0);
    return e * e;
}

// A soft radial glow licked by turbulence (more towards its edge), with a whiter, brighter core
// `core` of its radius across, and an edge cooler than its colour: deeper, dimmer.
fn sprite_glow(p: vec2<f32>, r: f32, color: vec3<f32>, core: f32, seed: f32) -> Shade {
    let o = vec2<f32>(seed * 61.7, seed * 23.3) + 3.0;
    let flicker = fbm(p * 1.6 + o, effect_octaves(2));
    let rr = r * (1.0 + 0.5 * flicker * smoothstep(0.0, 0.7, r));
    // Light falls off fast from what gives it and then lingers: bright as it may be, its middle alone
    // is burnt out, and it never ends at an edge.
    let near = max(1.0 - rr * rr, 0.0);
    let body = near * near / (1.0 + 6.0 * rr * rr) * rim_ease(r);
    let w = mix(0.1, 0.75, clamp(core, 0.0, 1.0));
    let hot = exp(-(rr * rr) / (w * w) * 1.4);
    let peak = max(brightest(color), 1e-4);
    let cool = color * color / peak;
    let warm = mix(cool, color, smoothstep(0.05, 0.6, body));
    let light = mix(warm, vec3<f32>(peak), hot * 0.6) * (0.9 + hot * 1.1);
    return glowing(light, body);
}

// A puff of smoke or dust: gas, not a ball. A body out of round and turned its own way (`seed`),
// its thickness heaped up and torn by noise carried along by coarser noise, the more so the more
// `ragged`; light passes as much of it as it is thin (Beer's law), so it thins out to nothing with
// no outline at all. Shaded by how its thickness slopes, gently: light scatters about inside gas, so
// its shaded side is dim rather than black, its thin parts as bright as what falls on them.
fn sprite_puff(
    p: vec2<f32>,
    r: f32,
    color: vec3<f32>,
    ragged_param: f32,
    seed: f32,
    up: vec2<f32>,
    sun: vec3<f32>,
    footprint: f32,
) -> Shade {
    let ragged = clamp(ragged_param, 0.0, 1.0);
    let own = fract(fract(seed) * vec3<f32>(113.7, 71.3, 37.9));
    let o = own.xy * 91.0 + 5.0;
    // Carried about by a broad churn, then an egg lying its own way.
    let churn = noise_d(p * 1.15 + o);
    let at = p + churn.yz * (0.1 + 0.07 * ragged);
    let turn = vec2<f32>(cos(own.z * PI), sin(own.z * PI));
    let long = 1.02 + 0.3 * own.x;
    let egg = vec2<f32>(dot(at, turn) * long, dot(at, vec2<f32>(-turn.y, turn.x)) * (2.25 - long));
    let body = 1.0 - dot(egg, egg) * 1.3;
    let least = mix(0.55, 0.85, ragged);
    if (body < -least || r >= 1.0) {
        // Nothing the noise below could raise out of nothing.
        return glowing(color, 0.0);
    }
    let heaps = fbm_d(at * 2.3 + o * 1.7, effect_octaves(4), footprint * 2.3);
    let thick = max(body * 0.95 + heaps.x * mix(1.0, 1.55, ragged) - 0.22 * ragged, 0.0) * (1.0 - smoothstep(0.62, 1.0, r));
    let cover = 1.0 - exp(-thick * thick * 2.6);

    // Which way it faces, by how its thickness slopes (the egg's, turned back, and the heaps').
    let fall = vec2<f32>(egg.x * long, egg.y * (2.25 - long)) * 2.5;
    let slope = -(turn * fall.x + vec2<f32>(-turn.y, turn.x) * fall.y) + heaps.yz * 1.6;
    let n = normalize(vec3<f32>(-slope * 0.3 * min(thick * 1.6, 1.0), 1.0));
    // Deep in it, and under it, a little less light arrives.
    let deep = smoothstep(0.35, 1.3, thick);
    let under = 0.5 - 0.5 * clamp(dot(n.xy, up) * 1.6 + dot(p, up) * 0.5, -1.0, 1.0);
    let folds = 1.0 - deep * (0.12 + 0.34 * under);
    let lit = 0.72 + 0.3 * dot(n.xy, up) + 0.25 * max(dot(n, sun), 0.0);
    return Shade(color * lit * folds, cover, n, folds, 1.0 - cover);
}

// A spark: a hard bright point, white at its heart; stretched, a streak drawn out behind it, widest
// just behind its head and tapering to nothing, brightest at the head.
fn sprite_spark(p: vec2<f32>, reach: f32, color: vec3<f32>) -> Shade {
    let t = clamp(p.x / (1.0 + reach) * 0.5 + 0.5, 0.0, 1.0);
    let drawn = smoothstep(0.0, 0.6, reach);
    // Its half width along it, and the round of its head.
    let wide = mix(1.0, 0.1 + 0.9 * pow(t, 1.3), drawn);
    let beyond = max(abs(p.x) - reach, 0.0);
    let y = p.y / wide;
    let r2 = beyond * beyond + y * y;
    let body = exp(-r2 * 6.5) * rim_ease(sqrt(r2));
    let hot = exp(-r2 * 30.0) * mix(1.0, t * t, drawn);
    let head = mix(1.0, 0.04 + 0.96 * t * t * t, drawn);
    let white = vec3<f32>(brightest(color));
    let light = mix(color, white, hot * 0.7) * (1.0 + hot * 3.0) * (0.55 + 0.45 * head);
    return glowing(light, body * head);
}

// A front running outwards, `thickness` of the radius wide: never a drawn circle. Its radius
// wanders with the direction, it is thick here and thread thin there, frayed on its inside, and
// stretches of it are missing (`seed`: which). Swelling to a bright outer rim, never thinner than about
// a pixel.
fn sprite_ring(p: vec2<f32>, r: f32, aa: f32, thickness: f32, color: vec3<f32>, seed: f32) -> Shade {
    let t = clamp(thickness, 0.005, 1.0);
    let dir = p / max(r, 1e-4);
    let o = vec2<f32>(seed * 41.3, seed * 17.9);
    let broad = noise(dir * 1.8 + o);
    let fine = noise(dir * 8.0 + o * 2.3 + r * 2.0);
    let outer = 0.93 - aa * 1.5 + 0.05 * broad + 0.02 * fine;
    let wide = max(t * (0.75 + 0.6 * broad + 0.35 * fine), aa * 2.5);
    let x = clamp((r - outer + wide) / wide, 0.0, 1.0);
    let rise = x * x * (3.0 - 2.0 * x);
    let edge = 1.0 - smoothstep(outer - max(wide * 0.18, aa), outer + aa, r);
    let gaps = smoothstep(-0.3, 0.25, 0.65 * broad + 0.45 * fine + 0.12);
    let band = rise * rise * edge * gaps * min(t / wide, 1.0);
    let white = vec3<f32>(brightest(color));
    let light = mix(color, white, rise * edge * 0.3) * (0.8 + 0.6 * rise * edge);
    return glowing(light, band);
}

// A glossy bead of liquid: its body in its colour, a rim of sky light, a glint towards the sun
// (or the sky above) and a soft caustic opposite it; stretched, a flying droplet, its tail
// thinning.
fn sprite_drop(
    p: vec2<f32>,
    q: vec2<f32>,
    r: f32,
    aa: f32,
    reach: f32,
    color: vec3<f32>,
    up: vec2<f32>,
    sun: vec3<f32>,
) -> Shade {
    // Drawn out by its speed it thins to a tail behind it, never a pill.
    let t = clamp(p.x / (1.0 + reach) * 0.5 + 0.5, 0.0, 1.0);
    let drawn_out = smoothstep(0.0, 0.6, reach);
    let size = 0.9 * mix(1.0, mix(0.12, 1.0, smoothstep(0.0, 0.9, t)), drawn_out);
    let rr = r / size;
    let edge = 1.0 - smoothstep(max(1.0 - aa * 2.0 / size, 0.0), 1.0, rr);
    let flat_q = q / size;
    let n = vec3<f32>(flat_q * min(1.0, 0.999 / max(rr, 1e-4)), sqrt(max(1.0 - rr * rr, 0.0)));
    // Lit by the sun where it is above the horizon, else from above.
    let above = smoothstep(-0.05, 0.25, sun.z + 0.5);
    let key = normalize(mix(vec3<f32>(up, 0.6), sun, above) + vec3<f32>(0.0, 0.0, 0.35));
    let diffuse = clamp(dot(n, key) * 0.5 + 0.5, 0.0, 1.0);
    let rim = pow(1.0 - n.z, 2.5);
    let h = normalize(key + vec3<f32>(0.0, 0.0, 1.0));
    // In flight it is a smear, not a marble: its one bright point smears out with it.
    let glint = pow(max(dot(n, h), 0.0), 90.0) * mix(9.0, 1.5, drawn_out);
    let caustic = exp(-dot(flat_q + key.xy * 0.45, flat_q + key.xy * 0.45) * 9.0) * 0.6;
    let peak = brightest(color);
    let head = mix(1.0, mix(0.15, 1.0, t), drawn_out);
    let light = color * (0.3 + 0.55 * diffuse + caustic) + vec3<f32>(peak * 0.5 + mix(0.1, 0.02, drawn_out)) * rim
        + vec3<f32>(glint * (0.5 + peak));
    return Shade(light, edge * mix(0.8, 1.0, rim) * head, n, 1.0, 0.0);
}

// What the scene's light makes of a sprite of albedo `albedo`, shaded `s` (its normal in the
// sprite's frame, turned into the world by `axis_x`, `axis_y` and `towards`, the way to the eye),
// where the key light reaches `shadow` of it and the local lights give `local` (both gathered at
// its corners: see the top): the key light (the sun or the moon), wrapped round it as a soft
// thing is, and through its thin parts towards it; the sky's ambient; the local lights. A drop
// (`glossy`) adds the sky in its rim and the key light's glint.
fn scene_lit(
    s: Shade,
    albedo: vec3<f32>,
    axis_x: vec3<f32>,
    axis_y: vec3<f32>,
    towards: vec3<f32>,
    glossy: bool,
    shadow: f32,
    local_light: Gathered,
) -> vec3<f32> {
    let n = normalize(axis_x * s.normal.x + axis_y * s.normal.y + towards * s.normal.z);
    let l = scene.sun_dir.xyz;
    let wrap = select(0.5, 0.0, glossy);
    let key = clamp((dot(n, l) + wrap) / (1.0 + wrap), 0.0, 1.0);
    let lining = phase_hg(dot(-towards, l), 0.55) * s.through * 2.5;
    let sun = scene.sun_color.rgb * shadow * (key + lining) / PI;
    let sky = sh_irradiance(n);
    let local = gathered_diffuse(local_light, n, wrap);
    var light = albedo * ((sun + sky) * s.occlusion + local);
    if (glossy) {
        let fresnel = 0.02 + 0.98 * pow(1.0 - clamp(dot(n, towards), 0.0, 1.0), 5.0);
        var r = reflect(-towards, n);
        r = normalize(vec3<f32>(r.x, abs(r.y), r.z));
        let h = normalize(l + towards);
        let a = 0.04;
        let n_l = clamp(dot(n, l), 0.0, 1.0);
        let glint = d_ggx(clamp(dot(n, h), 0.0, 1.0), a) * v_smith(clamp(dot(n, towards), 1e-3, 1.0), n_l, a) * n_l;
        light = light * (1.0 - fresnel) + sky_radiance(r, false) * fresnel
            + scene.sun_color.rgb * shadow * glint * f_schlick(vec3<f32>(0.02), clamp(dot(l, h), 0.0, 1.0));
    }
    return light;
}

// What water shows looking back along `v` (unit, towards the eye) at its surface turned to `n`:
// the sky reflected (with fresnel) and the sun's glint, over the water's own colour lit by the
// sky; `fs_water`'s shading without clouds, the shore or shadows. `a`: the glint's roughness.
fn water_seen(n: vec3<f32>, v: vec3<f32>, water: vec3<f32>, a: f32) -> vec3<f32> {
    let n_v = clamp(dot(n, v), 1e-3, 1.0);
    let fresnel = 0.02 + 0.98 * pow(1.0 - n_v, 5.0);
    var r = reflect(-v, n);
    r = normalize(vec3<f32>(r.x, abs(r.y), r.z));
    let l = scene.sun_dir.xyz;
    let h = normalize(l + v);
    let n_l = clamp(dot(n, l), 0.0, 1.0);
    let glint = d_ggx(clamp(dot(n, h), 0.0, 1.0), a) * v_smith(n_v, n_l, a) * n_l;
    let sun = scene.sun_color.rgb * glint * f_schlick(vec3<f32>(0.02), clamp(dot(l, h), 0.0, 1.0));
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let body = water * (sh_irradiance(up) + scene.sun_color.rgb * clamp(l.y, 0.0, 1.0) * 0.3);
    return sky_radiance(r, false) * fresnel + body * (1.0 - fresnel) + sun;
}

// A ripple: what it changes of the water's light (`delta`, signed), and the flat water's own.
struct Ripple {
    delta: vec3<f32>,
    flat_water: vec3<f32>,
};

// A ripple lying in the plane of `axis_x` and `axis_y` (world), `p` across it in radii: a
// leading crest at 0.9 of its radius and, inside it, a train of crests each smaller than the one
// before (`train` 0: hardly any; 1: several, longer), `height` how steep they stand (0..1). Its
// rim wanders a little by `seed`. Shaded by what its slopes reflect against what the flat water
// there does, seen along `to_eye`; slopes finer than a few pixels flatten out.
fn sprite_ripple(
    p: vec2<f32>,
    r: f32,
    aa: f32,
    train: f32,
    height: f32,
    seed: f32,
    water: vec3<f32>,
    axis_x: vec3<f32>,
    axis_y: vec3<f32>,
    to_eye: vec3<f32>,
) -> Ripple {
    let v = normalize(to_eye);
    var up = normalize(cross(axis_x, axis_y));
    up = select(up, -up, dot(up, v) < 0.0);
    // No ripple is a perfect circle: its radius wanders with the direction.
    let dir = p / max(r, 1e-4);
    let wobble = noise(dir * 1.7 + vec2<f32>(seed * 41.3, seed * 17.9)) * 0.035;
    let rr = r * (1.0 + wobble);
    let t = clamp(train, 0.0, 1.0);
    let wavelength = mix(0.075, 0.2, t);
    // Crests inside the rim, by how fast they die away.
    let count = mix(0.6, 3.0, t);
    let u = (0.9 - rr) / wavelength;
    // The height's slope along `u`: inside the leading crest a train, cos(2πu)·e^(-u/count); in
    // front of it the water falls back flat within about a quarter of a wavelength.
    var slope_u = 0.0;
    if (u >= 0.0) {
        let e = exp(-u / count);
        let phase = 2.0 * PI * u;
        slope_u = -(2.0 * PI * sin(phase) + cos(phase) / count) * e;
    } else {
        slope_u = -32.0 * u * exp(-16.0 * u * u);
    }
    // Rising outwards (u falls as r grows) turns the surface in towards the centre. Calm at the
    // very centre, and nothing finer than a few pixels.
    let resolve = smoothstep(1.5, 4.0, wavelength / max(aa, 1e-5));
    let calm = smoothstep(0.0, 0.25, rr) * (1.0 - smoothstep(0.93, 1.0, r));
    let rise = -clamp(height, 0.0, 1.0) * 0.075 * slope_u * resolve * calm;
    let radial = normalize(axis_x * dir.x + axis_y * dir.y);
    let n = normalize(up - radial * rise);
    let a = 0.012 + 0.05 * clamp(aa * 6.0, 0.0, 1.0);
    let flat_water = water_seen(up, v, water, a);
    return Ripple(water_seen(n, v, water, a) - flat_water, flat_water);
}

@fragment
fn fs_particle(in: ParticleOut) -> @location(0) vec4<f32> {
    let p = in.local.xy;
    let reach = in.local.z;
    // Radii from the centre line a stretch sweeps (a capsule; a disc unstretched).
    let q = vec2<f32>(sign(p.x) * max(abs(p.x) - reach, 0.0), p.y);
    let r = length(q);
    // How much the sprite changes across a pixel (here, in uniform control flow).
    let aa = max(fwidth(r), 1e-4);
    let footprint = max(max(fwidth(p.x), fwidth(p.y)), 1e-4);

    let kind = u32(round(in.params.x));
    let param = in.params.y;
    let seed = in.params.z;
    let up = in.frame_up_sun.xy;
    let sun = vec3<f32>(in.frame_up_sun.zw, in.sun_z);
    if (kind == SPRITE_RIPPLE) {
        let height = clamp(in.color.a, 0.0, 1.0);
        let ripple = sprite_ripple(p, r, aa, param, height, seed, in.color.rgb, in.world_x, in.world_y, in.to_eye);
        // Seen through the air in front, thinned like any sprite: the light its slopes add (as a
        // screen), and the share of the water behind dimmed where they reflect less.
        let keep = dot(in.fog_keep, vec3<f32>(0.2126, 0.7152, 0.0722)) * in.params.w;
        let added = encode_hdr(max(ripple.delta, vec3<f32>(0.0)) * in.fog_keep * in.params.w).rgb;
        let less = brightest(max(-ripple.delta, vec3<f32>(0.0))) / max(brightest(ripple.flat_water), 1e-3);
        let dim = clamp(less, 0.0, 0.9) * keep;
        return vec4<f32>(added, clamp(brightest(added) + dim, 0.0, 1.0));
    }
    var s = glowing(vec3<f32>(0.0), 0.0);
    if (kind == SPRITE_GLOW) {
        s = sprite_glow(p, r, in.color.rgb, param, seed);
    } else if (kind == SPRITE_PUFF) {
        s = sprite_puff(p, r, in.color.rgb, param, seed, up, sun, footprint);
    } else if (kind == SPRITE_SPARK) {
        s = sprite_spark(p, reach, in.color.rgb);
    } else if (kind == SPRITE_RING) {
        s = sprite_ring(p, r, aa, param, in.color.rgb, seed);
    } else if (kind == SPRITE_DROP) {
        s = sprite_drop(p, q, r, aa, reach, in.color.rgb, up, sun);
    }

    var there = clamp(s.cover, 0.0, 1.0) * in.params.w;
    if (kind == SPRITE_SPARK) {
        // White-hot and thinner than a pixel, it still fills more of the pixel than it covers: the
        // brighter, the more, so sparks are seen by day as by night.
        there = 1.0 - pow(1.0 - min(there, 0.999), 1.0 + 0.5 * log2(1.0 + brightest(s.light)));
    }
    let cover = there * soft_fade(in.clip.xy, in.emits_soft.y, in.emits_soft.z);
    let opacity = clamp(in.color.a, 0.0, 1.0);
    let emits = in.emits_soft.x;
    // What it reflects, only where some of it reflects and as much as it is there.
    var light = s.light * emits;
    if (emits < 1.0 && cover > 0.0 && (kind == SPRITE_PUFF || kind == SPRITE_DROP)) {
        var towards = normalize(cross(in.world_x, in.world_y));
        towards = select(towards, -towards, dot(towards, in.to_eye) < 0.0);
        let local = Gathered(in.air.rgb, in.air_way);
        let reflected =
            scene_lit(s, in.color.rgb, in.world_x, in.world_y, towards, kind == SPRITE_DROP, in.air.a, local);
        light = light + reflected * (1.0 - emits) * opacity;
    } else {
        light = s.light;
    }
    let seen = max(light, vec3<f32>(0.0)) * in.fog_keep + in.fog_add * opacity;
    let stored = encode_hdr(seen).rgb;
    // What it gives off screens over what is behind; what it reflects is laid over it as much as
    // it is there.
    let screen = brightest(stored) * select(1.0, emits, kind == SPRITE_PUFF || kind == SPRITE_DROP);
    // A glow is light and nothing else: it hides what is behind it as it outshines it, and a dim one
    // over a sunlit ground adds what little it has, never a grey smudge.
    let hides = opacity * select(1.0, smoothstep(0.15, 0.7, brightest(stored)), kind == SPRITE_GLOW);
    return vec4<f32>(stored * cover, cover * mix(screen, 1.0, hides));
}
