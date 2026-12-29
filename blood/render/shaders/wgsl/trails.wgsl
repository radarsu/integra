// Trails (effects/trails.blood): what a blade leaves in the air it cuts. Each cross section with the
// next is a small grid of its own: two quads for the body, from the hilt's side to the edge, and one for
// the edge, a line along the path of the blade's tip that always faces the eye. The body is
// streaks laid along the arc and worn away as they age, lit by the scene as a white haze would be
// but held short of white however near the light; the edge is thin, sharp on its outer side, and
// gives off what light its look says. After vfx.wgsl (`vfx_shown`, `vfx_out`).

struct TrailLook {
    // The body's tint and cover.
    tint: vec4<f32>,
    // The edge's tint and glow.
    edge: vec4<f32>,
    // The edge's width, shine and life; the body's shine.
    line: vec4<f32>,
    // The body's light, glow, fill and lean.
    body: vec4<f32>,
    // The streaks across a metre and along one; where the erosion starts and how soft it is.
    grain: vec4<f32>,
    // How far it bends what is behind it, metres; how much of the body its share of the picture
    // leaves; its place in the noise.
    more: vec4<f32>,
};

const TRAILS: u32 = 64u;

struct TrailLooks {
    looks: array<TrailLook, TRAILS>,
};

@group(1) @binding(0) var<uniform> trail_looks: TrailLooks;

struct TrailIn {
    // xyz: where the edge runs; w: its age, a share of its life
    @location(0) tip: vec4<f32>,
    // xyz: where the body starts; w: how much of it shows
    @location(1) inner: vec4<f32>,
    // xyz: the way the edge runs; w: how far it has run
    @location(2) way: vec4<f32>,
    @location(3) look: u32,
    @location(4) spare: vec3<f32>,
    // The next cross section's.
    @location(5) next_tip: vec4<f32>,
    @location(6) next_inner: vec4<f32>,
    @location(7) next_way: vec4<f32>,
    @location(8) next_look: u32,
    @location(9) next_spare: vec3<f32>,
};

struct TrailOut {
    @builtin(position) clip: vec4<f32>,
    // x: across the body, 0 its inner side to 1 the edge's path; y: metres in from the edge's
    // path; z: metres along it; w: its age
    @location(0) sheet: vec4<f32>,
    // x: how much of it shows; y: its view depth; z: across the edge's line, -1 to 1; w: how much
    // of a pixel the line fills
    @location(1) show: vec4<f32>,
    // x: its look; y: 1 for the edge, 0 for the body
    @location(2) @interpolate(flat) which: vec2<u32>,
    // The scene's light on it; and what the sun and the lamps glance off it, with which side of the
    // edge's line its body lies on in w (-1 to 1, 0 seen along its plane).
    @location(3) light: vec3<f32>,
    @location(4) shine: vec4<f32>,
    @location(5) fog_keep: vec3<f32>,
    @location(6) fog_add: vec3<f32>,
};

// How far the edge's line is drawn either side of its path, in halves of its width: its profile
// runs out there.
const TRAIL_LINE: f32 = 2.2;
// The most light the scene may lay on a body and on an edge, as the picture is exposed: 1 is a
// white wall in the light it is exposed for. A lamp or a bolt a step away then lights a cut
// without turning it into a white sheet.
const TRAIL_BODY_MOST: f32 = 0.95;
const TRAIL_EDGE_MOST: f32 = 1.6;

// How much of a light from `to_light` a streak lying along `way` glances at an eye `to_eye`: all of
// it where it lies square to the way half between the two (Kajiya and Kay's strand), as a blade's
// flat does when it runs through there.
fn trail_glance(way: vec3<f32>, to_light: vec3<f32>, to_eye: vec3<f32>) -> f32 {
    let between = to_light + to_eye;
    let along = dot(way, between) / max(length(between), 1e-3);
    return pow(max(1.0 - along * along, 0.0), 14.0);
}

// `light` as it is while the picture shows it well under `most`, and never past it.
fn trail_held(light: vec3<f32>, most: f32) -> vec3<f32> {
    let over = max(light.r, max(light.g, light.b)) * scene.display.x / most;
    return light / pow(1.0 + over * over * over, 1.0 / 3.0);
}

@vertex
fn vs_trail(@builtin(vertex_index) index: u32, in: TrailIn) -> TrailOut {
    // A quad's corners: x along the trail (this cross section, the next), y across.
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let corner = corners[index % 6u];
    let edge = index >= 12u;
    let on = corner.x > 0.5;
    let tip = select(in.tip, in.next_tip, on);
    let inner = select(in.inner, in.next_inner, on);
    let way = select(in.way, in.next_way, on);
    let look = trail_looks.looks[min(in.look, TRAILS - 1u)];
    let to_eye = normalize(view.eye.xyz - tip.xyz);
    let width = distance(tip.xyz, inner.xyz);

    var out: TrailOut;
    var world: vec3<f32>;
    var across = 1.0;
    out.show = vec4<f32>(inner.w, 0.0, 0.0, 1.0);
    if (edge) {
        // No thinner than a pixel, and dimmer by as much as it would be thinner.
        let depth = max(-(view.view * vec4<f32>(tip.xyz, 1.0)).z, 1e-3);
        let pixel = 2.0 * depth * view.viewport.w / view.viewport.y;
        // Widest a little behind the blade, a hair where it dies.
        let taper = (0.45 + 0.55 * smoothstep(0.0, 0.2, tip.w)) * (1.0 - 0.85 * smoothstep(0.15, 1.0, tip.w));
        let half_width = max(look.line.x * 0.5 * taper, 1e-5);
        let drawn = max(half_width, 0.55 * pixel);
        let side = cross(way.xyz, to_eye);
        let y = corner.y * 2.0 - 1.0;
        world = tip.xyz + side / max(length(side), 1e-3) * (y * drawn * TRAIL_LINE);
        out.show.z = y * TRAIL_LINE;
        out.show.w = half_width / drawn;
    } else {
        across = (f32(index / 6u) + corner.y) * 0.5;
        world = mix(inner.xyz, tip.xyz, across);
    }
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    let depth = max(-(view.view * vec4<f32>(world, 1.0)).z, 1e-3);
    out.show.y = depth;
    out.sheet = vec4<f32>(across, (1.0 - across) * width, way.w, tip.w);
    out.which = vec2<u32>(min(in.look, TRAILS - 1u), select(0u, 1u, edge));

    // Its body thins where it is seen along its own plane, where all of its streaks would lie in
    // one line; and all of it close to the eye, where it would lie over the picture.
    let plane = cross(way.xyz, tip.xyz - inner.xyz);
    let facing = dot(plane, to_eye) / max(length(plane), 1e-4);
    let near = smoothstep(0.5, 1.8, depth);
    out.show.x = out.show.x * near * select(look.more.y * smoothstep(0.04, 0.5, abs(facing)), 1.0, edge);

    // The sky as it falls on a haze, and the sun and the lamps through their shadows; and what the
    // two glance off steel running this way.
    let sun = scene.sun_color.rgb * air_shadow(world, depth);
    let lamps = point_gathered(world);
    let lamp_light = lamps.light * PI;
    let sky = sh_irradiance(vec3<f32>(0.0, 1.0, 0.0)) * 0.6 + sh_irradiance(to_eye) * 0.4;
    out.light = sky + (sun + lamp_light) * 0.6;
    let shine = sky * 0.35 + sun * trail_glance(way.xyz, scene.sun_dir.xyz, to_eye)
        + lamp_light * trail_glance(way.xyz, normalize(lamps.way + vec3<f32>(0.0, 1e-4, 0.0)), to_eye);
    out.shine = vec4<f32>(shine, clamp(facing * 5.0, -1.0, 1.0));
    out.fog_add = apply_fog(vec3<f32>(0.0), world);
    out.fog_keep = apply_fog(vec3<f32>(1.0), world) - out.fog_add;
    return out;
}

// Where a body `age` old lies across itself, its hilt's side drawn in towards the edge as it ages:
// the tail of a cut runs out to a point.
fn trail_across(across: f32, age: f32) -> f32 {
    return clamp(1.0 - (1.0 - across) / (1.0 - 0.6 * age), 0.0, 1.0);
}

// How thick the body lies at `sheet` before its streaks: most of it gathered against the edge, the
// rest thinner towards the hilt's side and nothing at it, running out softly at the edge's path
// (`pixel`: how much of the body's width a pixel is); coming up behind the blade and thinning as
// it ages.
fn trail_profile(sheet: vec4<f32>, lean: f32, pixel: f32) -> f32 {
    let across = trail_across(sheet.x, sheet.w);
    let rim = max(2.0 * pixel, 0.02);
    let gathered = 0.5 * pow(across, lean) + 0.5 * pow(across, lean * 4.0);
    return gathered * smoothstep(0.0, 0.4, across) * (1.0 - smoothstep(1.0 - rim, 1.0, across))
        * smoothstep(0.0, 0.06, sheet.w) * (1.0 - sheet.w * sheet.w);
}

// How much of a noise is left where a pixel is `foot` of its cells wide: what is finer than two
// pixels fades to its mean.
fn trail_fine(foot: f32) -> f32 {
    return clamp(2.0 - foot * 2.6, 0.0, 1.0);
}

@fragment
fn fs_trail(in: TrailOut) -> @location(0) vec4<f32> {
    let look = trail_looks.looks[in.which.x];
    let age = in.sheet.w;
    let show = clamp(in.show.x, 0.0, 1.0);
    // The streaks: long along the arc and fine across it, laid by how far the edge had run, so each
    // stays where the blade left it: three sizes of them, the finest the shortest.
    let at = vec2<f32>(in.sheet.z * look.grain.y + look.more.z, in.sheet.y * look.grain.x);
    let step = fwidth(at);
    let pixel = fwidth(in.sheet.x);
    let foot = max(step.x, step.y);
    let hair = noise(at * vec2<f32>(2.3, 3.1) + vec2<f32>(5.7, 31.9)) * trail_fine(foot * 3.1);
    let fine = noise(at) * trail_fine(foot);
    let broad = noise(at * vec2<f32>(0.61, 0.23) + vec2<f32>(17.3, 5.1)) * trail_fine(foot * 0.5);
    let soft = look.grain.w;

    var cover: f32;
    var light: vec3<f32>;
    if (in.which.y == 1u) {
        // The edge: sharp on its outer side, running out into the body on its inner one, uneven
        // along its run and broken as it goes.
        let inward = in.show.z * in.shine.w;
        let line = exp(-in.show.z * in.show.z * mix(1.8, 0.7, smoothstep(-0.4, 0.4, inward)))
            * (1.0 - smoothstep(1.4, TRAIL_LINE, abs(in.show.z))) * in.show.w;
        let gone = 1.0 - smoothstep(0.2, 1.0, age / max(look.line.z, 1e-3));
        let whole = smoothstep(-0.55, 0.35, 0.7 * fine + 0.5 * broad + 0.55 - 1.2 * age);
        cover = line * gone * whole * show * soft_fade(in.clip.xy, in.show.y, 0.05);
        light = trail_held(look.edge.rgb * (in.light * 0.5 + in.shine.rgb * look.line.y), TRAIL_EDGE_MOST)
            + vfx_shown(look.edge.rgb * look.edge.w);
    } else {
        let thick = trail_profile(in.sheet, look.body.w, pixel);
        // A streak is worn through where it is thinnest first, and all of them in the end.
        let grain = clamp(0.5 + 0.24 * hair + 0.27 * fine + 0.24 * broad, 0.0, 1.0);
        let worn = mix(look.grain.z, 1.0 + soft, age * sqrt(age));
        let left = smoothstep(worn - soft, worn + soft, grain + 0.25 * thick);
        let streak = min(5.0 * grain * grain * grain, 1.6);
        cover = look.tint.w * thick * left * mix(streak, 1.0, look.body.z) * show;
        cover = min(cover, look.tint.w) * soft_fade(in.clip.xy, in.show.y, 0.3);
        light = trail_held(look.tint.rgb * (in.light * look.body.x + in.shine.rgb * (look.line.w * streak)), TRAIL_BODY_MOST)
            + vfx_shown(look.tint.rgb * look.body.y);
    }
    if (cover < 0.002) {
        discard;
    }
    return vfx_out(light * cover, cover, 1.0, in.fog_keep, in.fog_add);
}
