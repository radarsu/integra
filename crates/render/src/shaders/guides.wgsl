// Guides (guides.rs): translucent, glowing shapes drawn into the scene after everything else.
// Prepended with common.wgsl (view, scene, fog, encode_hdr).
//
// Each fragment works out, from its look's pattern, how bright the guide is there (`light`, a
// multiple of the vertex colour) and how much of it is there (`cover`, 0..1). It is laid over the
// scene as an emissive layer of that opacity: premultiplied `encode_hdr(colour) · a` with alpha `a`.
// Blending stays within the encoded range, so a guide on bright sand reads as its own colour
// rather than blowing out, and one on dark stone glows.

struct GuideIn {
    @location(0) position: vec3<f32>,
    @location(1) look: f32,
    @location(2) coord: vec2<f32>,
    @location(3) params: vec4<f32>,
    @location(4) color: vec4<f32>,
    @location(5) through: f32,
    @location(6) draped: f32,
    @location(7) stark: f32,
};

struct GuideOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) look: f32,
    @location(2) coord: vec2<f32>,
    @location(3) params: vec4<f32>,
    @location(4) color: vec4<f32>,
    // How stark it is drawn, 0..1 (`Tint::stark`).
    @location(5) stark: f32,
};

const TAU: f32 = 6.28318531;
// The looks lying on the ground (`Look`).
const STROKE: u32 = 7u;
const DASHES: u32 = 10u;
const WASH: u32 = 11u;
// How tall the ground cover is that what lies on the ground is drawn over, metres: whatever stands
// lower than this on the ground under it (grass blades) is drawn under it. While the prepass's
// depth is known the solid things among it are told apart from the grass and stand in front
// (`standing`); while it is not, `COVER_BLIND`, about a foot's height.
const COVER: f32 = 0.25;
const COVER_BLIND: f32 = 0.12;
// The furthest a guide on the ground is pulled towards the camera to clear the ground cover, metres
// (seen almost edge-on, clearing all of it would pull it over whatever stands near it).
const COVER_REACH: f32 = 1.5;

fn place(in: GuideIn) -> GuideOut {
    var out: GuideOut;
    // Pulled a little towards the camera (more further away, where depth is coarser), so shapes
    // lying on a surface never fight it for depth. One lying on the ground (`draped`) is pulled
    // as far along the view as the ray rises `COVER` over the ground: grass standing on it, low
    // where its rim runs, would otherwise cut it into a flicker as the blades sway and as it moves
    // through them.
    let to_eye = view.eye.xyz - in.position;
    let d = max(length(to_eye), 1e-3);
    var pull = 0.012 + d * 0.0015;
    if (in.draped > 0.5) {
        let rise = max(to_eye.y / d, 1e-3);
        pull = max(pull, min(select(COVER_BLIND, COVER, scene.params.x > 0.5) / rise, COVER_REACH));
    }
    let pulled = in.position + to_eye / d * min(pull, d * 0.5);
    out.clip = view.view_proj * vec4<f32>(pulled, 1.0);
    out.world = in.position;
    out.look = in.look;
    out.coord = in.coord;
    out.params = in.params;
    out.color = in.color;
    out.stark = in.stark;
    return out;
}

// A guide as `fs_guide` draws it: placed, and, lying on the ground, the light that falls on the
// ground there (radiance off a white one), gathered once a vertex.
struct GuideSeen {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) look: f32,
    @location(2) coord: vec2<f32>,
    @location(3) params: vec4<f32>,
    @location(4) color: vec4<f32>,
    @location(5) stark: f32,
    @location(6) light: vec3<f32>,
};

// Whether a look lies on the ground.
fn grounded(look: u32) -> bool {
    return look == STROKE || look == DASHES || look == WASH;
}

@vertex
fn vs_guide(in: GuideIn) -> GuideSeen {
    let g = place(in);
    var light = vec3<f32>(0.0);
    if (grounded(u32(round(in.look)))) {
        let depth = max((view.view_proj * vec4<f32>(g.world, 1.0)).w, 1e-3);
        light = sh_irradiance(vec3<f32>(0.0, 1.0, 0.0)) + point_gathered(g.world).light * 0.7
            + scene.sun_color.rgb * air_shadow(g.world, depth) * max(scene.sun_dir.y, 0.0) / PI;
    }
    return GuideSeen(g.clip, g.world, g.look, g.coord, g.params, g.color, g.stark, light);
}

// Behind the scene only guides seen through (`Tint::through`) are drawn: every other one's
// triangles collapse to a point outside the view, so nothing in front of it is hatched over.
@vertex
fn vs_guide_hidden(in: GuideIn) -> GuideOut {
    var out = place(in);
    if (in.through < 0.5) {
        out.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0);
    }
    return out;
}

struct Glow {
    // How bright its bright parts are (a multiple of the colour), how much of the pixel is bright
    // rather than the dark underlay that gives it contrast on light ground (0..1), how much of the
    // guide is there at all (0..1), and how white-hot the bright parts burn (0..1: cores and edges
    // whiter, bodies keeping the hue).
    light: f32,
    bright: f32,
    cover: f32,
    hot: f32,
};

// What a look's pattern is anti-aliased against: up to two quantities that vary across it
// (`at`), and how much each changes from one pixel to the next (`px`, never zero).
//
// WGSL allows screen-space derivatives (`fwidth`) only in uniform control flow, and which look a
// fragment draws comes from its vertices, so nothing that branches on it may take one. A browser's
// WebGPU refuses the whole module otherwise (naga, natively, does not check), and with no guide
// pipelines every frame with a guide in it is dropped: the screen went black while a skill was
// aimed. So each look's quantities are measured first (`measure`: it branches, and takes no
// derivatives), their derivatives taken once before anything branches (`field`), and the patterns
// drawn from those.
struct Field {
    at: vec2<f32>,
    px: vec2<f32>,
};

// Where a lane's chevrons are: one apart, moving towards its end. The tip leads: edges lag
// behind the centre.
fn lane_phase(c: vec2<f32>, p: vec4<f32>, t: f32) -> f32 {
    if (p.z <= 0.0) {
        return 0.0;
    }
    return (c.x - t * p.y) / p.z + abs(c.y) * 0.42;
}

// How far round a disc, 0..1: clockwise from north (-z), seen from above.
fn disc_angle(c: vec2<f32>) -> f32 {
    return fract(atan2(c.x, -c.y) / TAU + 1.0);
}

// Metres to a hologram face's nearest edge.
fn panel_edge(c: vec2<f32>, p: vec4<f32>) -> f32 {
    let m = c * p.xy;
    return min(min(m.x, p.x - m.x), min(m.y, p.y - m.y));
}

// How far a ward's fragment is from its nearest thread (in threads round it) and from its
// lattice's nearest line (in cells): the lattice is two sets of lines crossing diagonally, a net
// of lozenges.
fn ward_lines(c: vec2<f32>, p: vec4<f32>) -> vec2<f32> {
    let thread = abs(fract(c.x * p.y + 0.5) - 0.5);
    let g = c.x * p.z;
    let h = c.y * p.w;
    let net = min(abs(fract(g + h) - 0.5), abs(fract(g - h) - 0.5));
    return vec2<f32>(thread, 0.5 - net);
}

// How far inside a ball's silhouette the ray from the eye through an orb's fragment passes
// (metres; negative outside it): `params` hold the ball's middle and its radius.
fn orb_edge(in: GuideOut) -> f32 {
    let ro = view.eye.xyz;
    let rd = normalize(in.world - ro);
    let oc = ro - in.params.xyz;
    let b = dot(oc, rd);
    return in.params.w - sqrt(max(dot(oc, oc) - b * b, 0.0));
}

fn sd_box(q: vec2<f32>, half: vec2<f32>) -> f32 {
    let d = abs(q) - half;
    return length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0);
}

// The distance to a capsule from `a` to `b` of radius `r`.
fn sd_capsule(c: vec2<f32>, a: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let pa = c - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h) - r;
}

// The distance to a chevron pointing up, its tip at `tip`, `k` its arms' slope, `w` how far each
// arm reaches out, `t` half its stroke.
fn sd_chevron(c: vec2<f32>, tip: f32, k: f32, w: f32, t: f32) -> f32 {
    return sd_capsule(vec2<f32>(abs(c.x), c.y), vec2<f32>(0.0, tip), vec2<f32>(w, tip - k * w), t);
}

// The distance to a glyph's shape across its square (negative inside): an arrow pointing up it,
// a cross, a mark (dot and ring), a blade's cut, two chevrons rising, or a bead.
fn glyph_distance(c: vec2<f32>, p: vec4<f32>) -> f32 {
    let kind = u32(round(p.x));
    var d = 1.0;
    if (kind == 3u) {
        // A crescent along the diagonal, widest in its middle, bowed toward the top left.
        let s = 0.70710678;
        let a = vec2<f32>(c.x * s + c.y * s, c.y * s - c.x * s);
        let u = clamp(a.x / 0.92, -1.0, 1.0);
        let swell = 1.0 - u * u;
        let bow = 0.16 * swell;
        let half = 0.025 + 0.15 * swell;
        d = max(abs(a.y - bow) - half, abs(a.x) - 0.92);
        return d;
    }
    if (kind == 4u) {
        d = min(sd_chevron(c, 0.62, 0.95, 0.62, 0.13), sd_chevron(c, 0.0, 0.95, 0.62, 0.13));
        return d;
    }
    if (kind == 5u) {
        return length(c) - 0.42;
    }
    if (kind == 0u) {
        let k = 0.75;
        let head = max(-(c.y - 0.05), (abs(c.x) + k * c.y - 0.72) / sqrt(1.0 + k * k));
        let stem = sd_box(c - vec2<f32>(0.0, -0.38), vec2<f32>(0.16, 0.44));
        d = min(head, stem);
    } else if (kind == 1u) {
        let s = 0.70710678;
        let a = vec2<f32>(c.x * s - c.y * s, c.x * s + c.y * s);
        d = min(sd_box(a, vec2<f32>(0.82, 0.14)), sd_box(a.yx, vec2<f32>(0.82, 0.14)));
    } else {
        let r = length(c);
        d = min(abs(r - 0.68) - 0.09, r - 0.2);
    }
    return d;
}

// What a fragment's look anti-aliases against (see `Field`): a lane, how far across it and its
// chevrons' phase; a disc, how far out and round; a panel, its edge; a glyph, its shape; a stroke,
// how far across it and along; a wash, how far out.
fn measure(in: GuideOut, t: f32) -> vec2<f32> {
    let c = in.coord;
    let p = in.params;
    let look = u32(round(in.look));
    if (look == 1u) {
        return vec2<f32>(c.y, lane_phase(c, p, t));
    } else if (look == 2u) {
        return vec2<f32>(length(c), disc_angle(c));
    } else if (look == 4u) {
        return vec2<f32>(panel_edge(c, p), 0.0);
    } else if (look == 5u) {
        return vec2<f32>(glyph_distance(c, p), 0.0);
    } else if (look == 6u) {
        return c;
    } else if (look == STROKE || look == DASHES) {
        return c.yx;
    } else if (look == WASH) {
        return vec2<f32>(length(c), 0.0);
    } else if (look == 8u) {
        return ward_lines(c, p);
    } else if (look == 9u) {
        return vec2<f32>(orb_edge(in), 0.0);
    }
    return vec2<f32>(0.0);
}

// Called only where control flow is uniform (see `Field`).
fn field(in: GuideOut, t: f32) -> Field {
    let at = measure(in, t);
    return Field(at, max(fwidth(at), vec2<f32>(1e-5)));
}

// A lane: a dark glassy body between bright edges, a hot core, chevrons flowing towards its end;
// fading in from where it starts, lit up over its last metre.
fn lane(c: vec2<f32>, p: vec4<f32>, f: Field) -> Glow {
    let across = abs(c.y);
    let w = f.px.x * 1.5;
    let body = 1.0 - smoothstep(1.0 - w, 1.0, across);
    let core = exp(-across * across * 30.0);
    let rim = smoothstep(0.72, 0.9, across) * body;
    var chevron = 0.0;
    if (p.z > 0.0) {
        let phase = fract(f.at.y);
        let fw = f.px.y * 1.5;
        chevron = smoothstep(0.0, 0.02 + fw, phase) * (1.0 - smoothstep(0.14, 0.2 + fw, phase)) * body;
    }
    let start = smoothstep(0.0, max(p.w, 1e-3), c.x);
    let end = 1.0 - smoothstep(p.x - 0.1, p.x, c.x);
    let near_end = smoothstep(p.x - 1.2, p.x, c.x);
    let shape = start * end;
    let lit = max(max(core * 0.8, rim), chevron);
    return Glow(1.3 * (1.0 + 0.4 * near_end), lit, (0.38 * body + 0.62 * lit) * shape, core * 0.45 + chevron * 0.2);
}

// A disc on a plane: a crisp bright rim (drawn part way round for a progress, in dashes if asked), a
// dark fill brightening towards the rim, and a wave of light rolling outwards.
fn disc(p: vec4<f32>, t: f32, f: Field) -> Glow {
    let r = f.at.x;
    let w = f.px.x * 1.2;
    let inside = 1.0 - smoothstep(1.0 - w, 1.0, r);
    let inner = 1.0 - max(p.x, 0.005);
    let rim = smoothstep(inner - w, inner, r) * inside;
    let a = f.at.y;
    var arc = 1.0;
    if (p.z < 0.999) {
        arc = mix(0.15, 1.0, 1.0 - smoothstep(p.z - 0.003, p.z + 0.003, a));
    }
    var dash = 1.0;
    if (p.w > 0.0) {
        let d = fract(a * p.w + t * 0.06);
        let dw = f.px.y * p.w * 1.5;
        dash = smoothstep(0.0, dw, d) * (1.0 - smoothstep(0.6, 0.6 + dw, d));
    }
    let ring = rim * arc * dash;
    let edge_glow = p.y * smoothstep(0.55, 1.0, r) * inside * 0.45;
    let wave_at = fract(t * 0.5);
    let wave = p.y * exp(-(r - wave_at) * (r - wave_at) * 120.0) * (1.0 - wave_at) * inside * 0.6;
    let lit = max(ring, edge_glow + wave);
    let fill = p.y * inside * 0.32;
    return Glow(1.35, clamp(lit * 1.2, 0.0, 1.0), max(ring, max(fill, lit * 0.8)), ring * 0.3);
}

// How much of a dash and the gap after it is dash (`marks.rs`'s `DASH_DRAWN`).
const DASH: f32 = 0.62;
// How far across its stroke an ember reaches where the fire has passed, and where it is still to
// come (smouldering). Neither is ever thinner than about a pixel.
const EMBER: vec2<f32> = vec2<f32>(0.62, 0.36);
// How bright the smoulder is beside the fire.
const SMOULDER: f32 = 0.8;
// How far either side of the fire's front it flares, metres.
const FLARE: f32 = 0.35;
// A stroke whose clock's part is still to come, when it does not burn: how much of it shows.
const WAITING: f32 = 0.3;

// One size of a brush's bristles, `fine` streaks across half a stroke and `long` of them a metre along
// it, left out where a pixel (`px` across) is too coarse to show them.
fn streaks(along: f32, y: f32, fine: f32, long: f32, seed: f32, px: f32) -> f32 {
    return noise(vec2<f32>(along * long + seed, y * fine + seed * 2.3)) * (1.0 - smoothstep(0.55, 1.1, px * fine));
}

// A stroke of a brush on the ground: `at` = (how far across, -1..1, how far along); `params` = (half
// its width in metres, how far the fire has passed here, how heavy it is here, dashes a second).
// Its edges wander as a brush's do and its paint lies in the bristles' streaks, drier towards its
// sides. Not stark, it is pigment. Stark, it is scorched into the ground: char, and an ember running
// through it in threads, a thin broken smoulder until its fire has passed, then burning, white where it
// is hottest, with the fire's two fronts flaring as they run.
fn stroke(in: GuideOut, t: f32, f: Field, dashed: bool) -> Glow {
    let half = max(in.params.x, 1e-3);
    let px = f.px.x;
    let w = px * 1.2;
    let y = f.at.x;
    let across = abs(y);
    // A pixel's size on the ground, the longer way.
    let foot = max(px * half, select(f.px.y, 0.0, dashed));
    let coarse = 0.5 + 0.5 * noise(in.world.xz * 2.7);
    let grain = mix(0.5, 0.5 + 0.5 * noise(in.world.xz * 10.3), 1.0 - smoothstep(0.2, 0.5, foot * 10.3));
    let along = f.at.y;
    let n = 0.8 * streaks(along, y, 2.2, 0.5, 7.3, px) + streaks(along, y, 5.0, 0.9, 3.1, px)
        + 0.8 * streaks(along, y, 11.0, 1.6, 1.7, px);
    let paint = clamp(0.5 + 0.75 * n, 0.0, 1.0);

    var reach = 1.0 - 0.2 * coarse - 0.12 * grain - 0.3 * (1.0 - paint) * smoothstep(0.3, 0.9, across);
    if (dashed) {
        // Each dash a dab: blunt, a little narrower where the brush comes down and lifts.
        let d = fract(along - t * in.params.w);
        let from_end = min(d, DASH - d);
        let dw = f.px.y * 1.5;
        reach = reach * sqrt(clamp(from_end / 0.1, 0.0, 1.0)) * smoothstep(-dw, dw, from_end);
        reach = select(reach, 0.0, from_end <= 0.0);
    }
    let body = (1.0 - smoothstep(reach - w, reach, across)) * step(1e-3, reach);

    let burn = in.params.y;
    let clocked = burn < 500.0;
    let passed = smoothstep(-0.1, 0.1, burn);
    let front = select(0.0, exp(-burn * burn / (FLARE * FLARE)), clocked);

    // Pigment: the ground shows between the streaks, most towards the sides.
    let bare = smoothstep(0.3, 1.0, across / max(reach, 1e-3)) * (1.0 - smoothstep(0.25, 0.6, paint));
    let thick = (1.0 - 0.9 * bare) * (0.45 + 0.55 * smoothstep(0.15, 0.6, paint));
    let laid = Glow(1.0 + 0.35 * paint + 0.3 * front, 1.0, body * mix(WAITING, 1.0, passed) * thick, 0.1 + 0.3 * front);

    // Scorched. How hot it is across it: hottest along its middle, in threads.
    let wide = max(mix(EMBER.y, EMBER.x, passed) * (1.0 + 0.3 * front), w * 0.6);
    let off = abs(y - (coarse - 0.5) * 0.3) / wide;
    let core = 1.0 - smoothstep(0.0, 1.0 + w / wide, off);
    let heat = core * mix(0.75, 1.15, passed) + (paint - 0.5) * mix(0.9, 0.75, passed) - 0.12;
    let flicker = 0.5 + 0.5 * noise(vec2<f32>((in.world.x - in.world.z) * 1.9, t * 2.6));
    let broken = mix(smoothstep(0.2, 0.5, grain) * (0.6 + 0.4 * flicker), 1.0, passed);
    let ember = smoothstep(0.14, 0.3, heat) * broken;
    // White where it is hottest, if it is wide enough on the picture for its hue to show either side.
    let shows = passed * (1.0 - smoothstep(0.3, 0.7, w));
    // In licks running along it, not one unbroken core.
    let licks = 0.5 * noise(vec2<f32>(along * 1.7 - t * 0.9, y * 1.4)) + 0.35 * noise(vec2<f32>(along * 4.3 - t * 2.1, y * 2.6 + 9.0));
    let heart = smoothstep(0.75, 1.35, heat + 0.1 * n + licks) * shows;
    let middle = smoothstep(0.7, 1.0, core) * shows;
    let glow = mix(SMOULDER * (0.8 + 0.4 * flicker), 0.65 + 0.25 * flicker + 0.5 * clamp(heat, 0.0, 1.0)
        + 0.25 * middle + 0.55 * heart, passed) + 0.8 * front;
    let hot = max(max(heart * 0.9, middle * 0.35), max(front * 0.6 * ember, 0.05));
    let scorch = Glow(glow, ember, body * mix(0.9, 1.0, ember), clamp(hot, 0.0, 1.0));

    let s = in.stark;
    return Glow(mix(laid.light, scorch.light, s), mix(laid.bright, scorch.bright, s), mix(laid.cover, scorch.cover, s),
        mix(laid.hot, scorch.hot, s));
}

// The inside of a disc on the ground, washed over thinly, a little stronger towards its rim.
fn wash(p: vec4<f32>, f: Field) -> Glow {
    let r = f.at.x;
    let inside = 1.0 - smoothstep(1.0 - f.px.x * 1.2, 1.0, r);
    return Glow(0.8, 1.0, p.x * inside * (0.12 + 0.16 * r * r), 0.0);
}

// A shell: almost nothing face on, a soft glow where it turns away.
fn shell(c: vec2<f32>, p: vec4<f32>) -> Glow {
    let edge = 1.0 - clamp(c.x, 0.0, 1.0);
    let fres = edge * edge * edge;
    return Glow(0.6 + fres * p.x, 1.0, 0.02 + fres * 0.45, fres * 0.2);
}

// A hologram face: bright edges, a faint glassy body, scan lines rising.
fn panel(p: vec4<f32>, world: vec3<f32>, t: f32, f: Field) -> Glow {
    let edge = f.at.x;
    let w = f.px.x * 1.5;
    let line = 1.0 - smoothstep(p.z, p.z + w, edge);
    let glow = exp(-max(edge - p.z, 0.0) * 14.0) * 0.4;
    let scan = p.w * smoothstep(0.8, 1.0, fract(world.y * 3.0 - t * 0.7)) * 0.5;
    let lit = max(line, glow + scan);
    return Glow(1.3, clamp(0.35 + lit, 0.0, 1.0), max(line * 0.95, 0.16 + glow * 0.4 + scan * 0.25), line * 0.25);
}

// A glyph (`glyph_distance`), bright, on a dark halo.
fn glyph(c: vec2<f32>, f: Field) -> Glow {
    let d = f.at.x;
    let w = f.px.x * 1.2;
    let shape = 1.0 - smoothstep(-w, w, d);
    let halo = exp(-max(d, 0.0) * 12.0) * (1.0 - smoothstep(0.85, 1.0, max(abs(c.x), abs(c.y))));
    return Glow(1.4, shape, max(shape, halo * 0.4), shape * 0.15);
}

// A blade's cut: a crescent of light from the blade out to where the blow reaches, its leading
// edge white-hot, its outer rim a crisp line (how far it reaches), fading over what it swept,
// filled in as much as `p.y` says.
fn slash(p: vec4<f32>, f: Field) -> Glow {
    let across = clamp(f.at.x, 0.0, 1.0);
    let age = clamp(f.at.y, 0.0, 1.0);
    let w = f.px.x * 1.5;
    let life = (1.0 - age) * (1.0 - age);
    // Soft where it leaves the blade, a crisp bright rim at its reach.
    let body = smoothstep(0.0, 0.45, across);
    let rim = smoothstep(0.9 - w, 0.97, across) * (1.0 - smoothstep(1.0 - w, 1.0, across));
    let lead = exp(-age * age * 90.0) * p.x;
    let fill = clamp(p.y, 0.0, 1.0);
    let lit = clamp(max(rim, lead * body) + body * 0.35 * fill, 0.0, 1.0);
    let cover = (0.22 * body * fill + 0.78 * max(rim, lead * body)) * life;
    return Glow(1.6 + lead, lit, clamp(cover, 0.0, 1.0), max(rim * 0.5, lead));
}

// A ward: threads of light rising from its seals to its crown, a pulse climbing each, a faint
// net of lozenges between them, bands rising over it, its foot burning brightest, a glow where it
// turns away.
fn ward(c: vec2<f32>, p: vec4<f32>, t: f32, f: Field) -> Glow {
    let edge = 1.0 - clamp(p.x, 0.0, 1.0);
    let fres = edge * edge * edge;
    let tw = f.px.x * 1.5;
    let thread = (1.0 - smoothstep(0.012, 0.012 + tw, f.at.x)) * (1.0 - 0.5 * c.y);
    let climb = smoothstep(0.75, 1.0, fract(c.y * 2.5 - t * 0.6));
    let nw = f.px.y * 1.5;
    let net = (1.0 - smoothstep(0.02, 0.02 + nw, f.at.y)) * (0.25 + 0.35 * (1.0 - c.y));
    let foot = exp(-c.y * 22.0);
    let band = smoothstep(0.9, 1.0, fract(c.y * 5.0 - t * 0.25)) * (1.0 - c.y);
    let lit = clamp(max(thread * (0.65 + 0.35 * climb), net + band * 0.5 + foot), 0.0, 1.0);
    let cover = 0.025 + fres * 0.3 + net * 0.3 + thread * (0.5 + 0.3 * climb) + foot * 0.55 + band * 0.12;
    return Glow(1.2 + foot * 0.5, lit, clamp(cover, 0.0, 1.0), thread * 0.12 + foot * 0.2);
}

// `p` turned `a` radians about the up axis.
fn turn_up(p: vec3<f32>, a: f32) -> vec3<f32> {
    let s = sin(a);
    let c = cos(a);
    return vec3<f32>(c * p.x - s * p.z, p.y, s * p.x + c * p.z);
}

// A ball's surge at `p` (in the ball's radii from its middle) at time `t`: the light it gives off
// there (per radius of the ray), and how white-hot it burns there (0..1). A vortex whose arms wind
// into a core, filaments writhing along them; `fierce` (0 failing .. 1 whole): failing, it spins
// faster, writhes wilder and gutters; `gathered` (0 .. 1): its core drawn in and burning brighter.
fn surge(p: vec3<f32>, t: f32, fierce: f32, gathered: f32) -> vec2<f32> {
    let r = length(p);
    let rho = length(p.xz);
    let failing = 1.0 - fierce;
    // Faster towards its axis, twisting as it rises.
    let q = turn_up(p, t * (0.55 + 0.6 * failing) + (1.0 - rho) * 2.6 + p.y * 0.9);
    let arms = pow(0.5 + 0.5 * sin(3.0 * atan2(q.z, q.x) + rho * 7.0 - p.y * 2.0), 2.5);
    let warp = vec3<f32>(
        cloud_noise3(q * 1.6 + vec3<f32>(0.0, t * 0.35, 0.0)),
        cloud_noise3(q * 1.6 + vec3<f32>(5.2, -t * 0.3, 1.3)),
        cloud_noise3(q * 1.6 + vec3<f32>(-3.1, t * 0.25, 7.7)),
    );
    let n = cloud_noise3(q * 3.2 + warp * (1.1 + 0.7 * failing) - vec3<f32>(0.0, t * 0.6, 0.0));
    let filament = pow(1.0 - abs(n), 8.0) * (0.35 + 0.65 * arms);
    let core = exp(-r * r * mix(9.0, 20.0, gathered)) * (1.0 + 2.5 * gathered);
    let haze = 0.015 + 0.05 * arms;
    let inside = 1.0 - smoothstep(0.8, 1.0, r);
    let gutter = 1.0 - failing * 0.5 * (0.5 + 0.5 * sin(t * 17.0 + n * 6.0));
    let light = (core * 2.2 + filament * (2.6 + 1.0 * fierce) + haze) * inside * gutter;
    return vec2<f32>(light, clamp(core * core * 0.6 + filament * 0.12, 0.0, 1.0));
}

// An orb: its ball's surge (`surge`) marched along the ray from the eye through it, emitting in
// dark glass, so what lies behind the ball shows through it dimmed and crimson where the surge is
// thin; drawn on the ball's near side only, its edge the ball's own silhouette.
fn orb(in: GuideOut, t: f32, f: Field) -> Glow {
    let c = in.params.xyz;
    let radius = max(in.params.w, 1e-3);
    let ro = view.eye.xyz;
    let rd = normalize(in.world - ro);
    let oc = ro - c;
    let b = dot(oc, rd);
    let h = b * b - (dot(oc, oc) - radius * radius);
    if (dot(in.world - c, ro - in.world) <= 0.0 || h <= 0.0) {
        return Glow(0.0, 0.0, 0.0, 0.0);
    }
    let edge = smoothstep(0.0, f.px.x * 1.5, f.at.x);
    let s = sqrt(h);
    let t0 = max(-b - s, 0.0);
    let t1 = -b + s;
    let steps = 26;
    let dt = (t1 - t0) / f32(steps);
    let units = dt / radius;
    // Each pixel's ray starts its steps at its own offset, so they never band.
    let pixel = vec2<u32>(max(in.clip.xy, vec2<f32>(0.0)));
    let jitter = f32(pcg(pixel.x + pcg(pixel.y + 0x68e31da4u)) >> 8u) * (1.0 / 16777216.0);
    let fierce = clamp(in.coord.x, 0.0, 1.0);
    let gathered = clamp(in.coord.y, 0.0, 1.0);
    var emitted = 0.0;
    var hot = 0.0;
    var opacity = 0.0;
    for (var i = 0; i < steps; i = i + 1) {
        let p = (ro + rd * (t0 + (f32(i) + jitter) * dt) - c) / radius;
        let g = surge(p, t, fierce, gathered);
        let clear = 1.0 - opacity;
        emitted = emitted + clear * g.x * units;
        hot = hot + clear * g.x * g.y * units;
        opacity = opacity + clear * (1.0 - exp(-(0.55 + g.x * 0.5) * units));
    }
    let light = emitted / max(opacity, 0.05);
    let bright = clamp(light * 0.7, 0.0, 1.0);
    return Glow(max(light, 0.6), bright, clamp(opacity, 0.0, 1.0) * edge, hot / max(emitted, 1e-3));
}

fn evaluate(in: GuideOut) -> Glow {
    let t = scene.wind.z;
    // First, while control flow is still uniform (see `Field`).
    let f = field(in, t);
    let look = u32(round(in.look));
    if (look == 1u) {
        return lane(in.coord, in.params, f);
    } else if (look == 2u) {
        return disc(in.params, t, f);
    } else if (look == 3u) {
        return shell(in.coord, in.params);
    } else if (look == 4u) {
        return panel(in.params, in.world, t, f);
    } else if (look == 5u) {
        return glyph(in.coord, f);
    } else if (look == 6u) {
        return slash(in.params, f);
    } else if (look == STROKE) {
        return stroke(in, t, f, false);
    } else if (look == 8u) {
        return ward(in.coord, in.params, t, f);
    } else if (look == 9u) {
        return orb(in, t, f);
    } else if (look == DASHES) {
        return stroke(in, t, f, true);
    } else if (look == WASH) {
        return wash(in.params, f);
    }
    return Glow(0.0, 0.0, 0.0, 0.0);
}

// The colour a glow shows: its hue, burning whiter where it is hot, over a dark underlay of the
// same hue where it is not bright.
fn hue(color: vec3<f32>, g: Glow) -> vec3<f32> {
    let white = vec3<f32>(max(color.r, max(color.g, color.b)));
    let lit = mix(color, white, clamp(g.hot, 0.0, 1.0)) * g.light;
    return mix(color * 0.05, lit, clamp(g.bright, 0.0, 1.0));
}

// The exposure a guide's colour is chosen at (`Grade`'s own).
const CHOSEN_AT: f32 = 0.7846;

// How much brighter a guide of `look` glows in the scene than it was asked to, for it to be seen as
// it was asked to whatever exposure the scene's light is drawn at (a dim night's would wash its hue
// out to white). Not one that is a light in the scene itself (a blade's cut, a ward, an orb).
fn seen(look: u32) -> f32 {
    if (look == 6u || look == 8u || look == 9u) {
        return 1.0;
    }
    return CHOSEN_AT / max(scene.display.x, 1e-3);
}

fn composite(light: vec3<f32>, a: f32, world: vec3<f32>) -> vec4<f32> {
    let alpha = clamp(a, 0.0, 1.0);
    let fogged = apply_fog(light, world);
    return vec4<f32>(encode_hdr(max(fogged, vec3<f32>(0.0))).rgb * alpha, alpha);
}

// What the ground is worth where a stroke lies: charred, and painted (as a share of its hue).
const CHAR: vec3<f32> = vec3<f32>(0.022, 0.018, 0.016);
const PIGMENT: f32 = 0.35;

// The colour of what lies on the ground: the light falling on it given back by char or pigment, and
// what glows in it over that.
fn painted(in: GuideSeen, g: Glow) -> vec3<f32> {
    let color = in.color.rgb;
    let most = max(color.r, max(color.g, color.b));
    let matte = mix(color / max(most, 1e-3) * PIGMENT, CHAR, in.stark) * in.light;
    let bright = clamp(g.bright, 0.0, 1.0);
    let glow = mix(color, vec3<f32>(most), clamp(g.hot, 0.0, 1.0)) * g.light * bright;
    return matte * (1.0 - bright * in.stark) + glow * seen(STROKE);
}

// What stands lower than this over a stroke is the ground's own roughness, metres; from `.y` on it is
// something standing there.
const SOLE: vec2<f32> = vec2<f32>(0.035, 0.07);
// How much the ground may rise under half a stroke's width, as a share of it, and at most, metres: the
// stroke is level across, and the ground need not be.
const LEAN: vec2<f32> = vec2<f32>(0.35, 0.1);

// How much of what lies on the ground at `world` shows past what stands there: it is drawn over the
// ground cover, but not over a foot, a plinth or a stone, which the prepass (it knows no grass) saw
// before the ground there. `half` is half its width; `right` and `down` are how far `world` goes from
// this pixel to the next (taken while control flow is uniform: see `Field`).
fn standing(pixel: vec2<f32>, world: vec3<f32>, half: f32, right: vec3<f32>, down: vec3<f32>) -> f32 {
    if (scene.params.x < 0.5) {
        return 1.0;
    }
    // What was seen at this pixel and at two beside it (two pixels off: the prepass may be kept at
    // half the size).
    let here = solid_at(pixel, world);
    let across = solid_at(pixel + vec2<f32>(2.0, 0.0), world + right * 2.0) - here;
    let along = solid_at(pixel + vec2<f32>(0.0, 2.0), world + down * 2.0) - here;
    // Only what is about level may be the ground rising; a side is something's.
    let up = abs(normalize(cross(across, along) + vec3<f32>(0.0, 1e-9, 0.0)).y);
    let lean = min(half * LEAN.x, LEAN.y) * smoothstep(0.55, 0.8, up);
    return 1.0 - smoothstep(SOLE.x, SOLE.y, here.y - world.y - lean);
}

// Where the ray through `pixel` and `world` meets the first solid the prepass saw.
fn solid_at(pixel: vec2<f32>, world: vec3<f32>) -> vec3<f32> {
    let depth = max((view.view_proj * vec4<f32>(world, 1.0)).w, 1e-3);
    return view.eye.xyz + (world - view.eye.xyz) * (prepass_depth(pixel) / depth);
}

@fragment
fn fs_guide(in: GuideSeen) -> @location(0) vec4<f32> {
    let g = evaluate(GuideOut(in.clip, in.world, in.look, in.coord, in.params, in.color, in.stark));
    let right = dpdx(in.world);
    let down = dpdy(in.world);
    let look = u32(round(in.look));
    if (grounded(look)) {
        let half = select(in.params.x, 0.0, look == WASH);
        let shows = standing(in.clip.xy, in.world, half, right, down);
        return composite(painted(in, g), g.cover * in.color.a * shows, in.world);
    }
    return composite(hue(in.color.rgb, g) * seen(look), g.cover * in.color.a, in.world);
}

// Behind the scene: a third as strong, hatched across the screen, so it reads as "behind".
@fragment
fn fs_guide_hidden(in: GuideOut) -> @location(0) vec4<f32> {
    let g = evaluate(in);
    let hatch = step(0.5, fract((in.clip.x + in.clip.y) / 7.0));
    return composite(hue(in.color.rgb, g) * seen(u32(round(in.look))) * 0.8, g.cover * in.color.a * 0.32 * hatch, in.world);
}
