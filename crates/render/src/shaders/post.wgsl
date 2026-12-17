// Full-screen passes after the scene: screen-space ambient occlusion (from the prepass's view
// normals and depths), bloom (the light above a soft knee, a 13-tap downsample chain and a
// tent-filtered upsample chain, added back in place of the light it spread), depth of field for
// still images, the final composite (the impression of speed, a tint engulfing the picture or
// time slowed, blows landing and being struck from one side, exposure and the eye's correction of it, white balance, AgX tone mapping with
// contrast, the look, vignette, speed lines, dither, sRGB), the upscale of a picture drawn at a
// lower resolution (edge-adaptive, after AMD's FSR 1 EASU) and its sharpening (after FSR 1's
// RCAS), and, for still images, accumulation of jittered frames. The lens (`exposure_correction`,
// `look`) is the tier's: lens_high.wgsl or lens_fallback.wgsl.

struct Post {
    // x: exposure (linear factor), y: bloom strength, z: 1 to encode sRGB in the shader, w: accumulation weight
    a: vec4<f32>,
    // x: contrast, y: saturation, z: vignette, w: bloom levels
    grade: vec4<f32>,
    // rgb: white-balance multipliers, w: 1 for linear tone mapping
    balance: vec4<f32>,
    // x: projection[0][0], y: projection[1][1], z: AO radius in metres, w: AO intensity
    ao: vec4<f32>,
    // The impression of speed (`Speed`). x: amount, yz: focus (uv), w: speed lines
    speed: vec4<f32>,
    // x: flash, y: time in seconds, zw: the point kept sharp (uv)
    rush: vec4<f32>,
    // rgb: the lines' and the flash's tint
    tint: vec4<f32>,
    // A tint engulfing the picture (`Engulf`). rgb: the tint, w: amount
    engulf: vec4<f32>,
    // x: release, y: ripple, zw: unused
    engulf2: vec4<f32>,
    // Time slowed (`Slow`). x: amount, y: ripple, z: the ripple's strength
    slow: vec4<f32>,
    // rgb: the colour the shadows lean into and the rim glows with
    slow_tint: vec4<f32>,
    // x: bloom's threshold (exposed luminance; 0: everything blooms), y: its knee, as a share of
    // the threshold, z: depth of field's focus distance (metres), w: its blur per unit of defocus
    // (pixels at 1080 lines; 0: none)
    lens: vec4<f32>,
    // x: 1 when the copy of a still encodes sRGB, y: 1 when the sharpened picture is written to an
    // sRGB target (decoded back to linear), z: sharpening (0..1), w: 1 for an inset's picture
    // (`inset.rs`: the scene's cover kept as its alpha, premultiplied)
    output: vec4<f32>,
    // Blows landing (`ImpactPulse`), two vec4s each: [at (uv), radius (screen heights), amount],
    // [tint, ring progress]
    impacts: array<vec4<f32>, 4>,
    // Each blow's colour split
    impact_chroma: vec4<f32>,
    // Struck from one side (`EdgePulse`): xy the unit direction on screen (y down), z amount
    edge: vec4<f32>,
    // rgb: the arc's colour
    edge_tint: vec4<f32>,
    // Contact shadows. xyz: the way to the sun in view space, w: how far they march (metres; 0: none)
    contact: vec4<f32>,
    // x, y: the view depths they fade out between (metres), z: the thickness a depth sample is
    // taken to have (metres), w: 1 when ambient occlusion is drawn too
    contact_fade: vec4<f32>,
    // The night's grade of dim light (`night_dim` in tone.wgsl): rgb its white balance at full
    // dimness over the grade's own, w the saturation lost there
    dim: vec4<f32>,
};

@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var<uniform> post: Post;

struct FullOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

fn full_vertex(index: u32) -> FullOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: FullOut;
    out.clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@vertex
fn vs_full(@builtin(vertex_index) index: u32) -> FullOut {
    return full_vertex(index);
}

// WebGL's canvas has the opposite framebuffer origin from our intermediate targets.
@vertex
fn vs_canvas(@builtin(vertex_index) index: u32) -> FullOut {
    var out = full_vertex(index);
    out.clip.y = -out.clip.y;
    return out;
}

// ---- ambient occlusion --------------------------------------------------------------------------

fn view_position(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    return vec3<f32>(ndc.x * depth / post.ao.x, ndc.y * depth / post.ao.y, -depth);
}

// Scalable ambient obscurance (McGuire et al.): samples on a spiral around the pixel, each
// occluding by how far it rises above the tangent plane, falling off with distance.
@fragment
fn fs_ssao(in: FullOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(tex_a));
    let pixel = vec2<i32>(in.clip.xy);
    let g = textureLoad(tex_a, pixel, 0);
    let depth = g.w;
    if (depth > 900.0) {
        return vec4<f32>(1.0, depth, 1.0, 1.0);
    }
    let n = normalize(g.xyz);
    let p = view_position(in.uv, depth);
    // A 4×4 pattern, which the 4×4 blur afterwards averages away exactly.
    let cell = vec2<u32>(pixel) % vec2<u32>(4u);
    let bayer = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    let dither = bayer[cell.y * 4u + cell.x] / 16.0;
    let contact = contact_shadow(p, n, depth, size, dither);
    if (post.contact_fade.w < 0.5) {
        return vec4<f32>(1.0, depth, contact, 1.0);
    }
    // Radius in pixels at this depth, capped (with the world radius shrunk to match) so
    // close-ups stay cheap and local.
    let full_px = post.ao.z * post.ao.y * 0.5 * f32(size.y) / depth;
    let radius_px = min(full_px, 48.0);
    let radius = post.ao.z * radius_px / max(full_px, 1e-4);
    if (radius_px < 1.0) {
        return vec4<f32>(1.0, depth, contact, 1.0);
    }
    let noise = dither * 6.2831853;
    let count = 12;
    var sum = 0.0;
    let r2 = radius * radius;
    for (var i = 0; i < count; i = i + 1) {
        let alpha = (f32(i) + 0.5) / f32(count);
        let angle = alpha * 6.2831853 * 3.0 + noise;
        let h = radius_px * alpha;
        let offset = vec2<f32>(cos(angle), sin(angle)) * h;
        let q_pixel = clamp(vec2<i32>(in.clip.xy + offset), vec2<i32>(0), size - 1);
        let q_depth = textureLoad(tex_a, q_pixel, 0).w;
        let q_uv = (vec2<f32>(q_pixel) + 0.5) / vec2<f32>(size);
        let q = view_position(q_uv, q_depth);
        let v = q - p;
        let vv = dot(v, v);
        let vn = dot(v, n);
        let f = max(r2 - vv, 0.0) / r2;
        sum = sum + f * f * f * max((vn - 0.003 * depth) / (vv + 0.01 * r2), 0.0) * radius;
    }
    let ao = clamp(1.0 - sum * post.ao.w * 2.0 / f32(count), 0.0, 1.0);
    return vec4<f32>(ao, depth, contact, 1.0);
}

// Steps of a contact shadow's march.
const CONTACT_STEPS: i32 = 12;

// Contact shadows: how much of the sun reaches view-space point `p` (normal `n`, `depth` metres
// away) past what the prepass's depth holds between it and the sun, a short march away (`post.contact`):
// 1 lit, 0 shadowed. A sample nearer the eye than the ray, by no more than a depth sample's
// thickness, blocks it; the march starts a step off the surface, `dither` of a step further.
fn contact_shadow(p: vec3<f32>, n: vec3<f32>, depth: f32, size: vec2<i32>, dither: f32) -> f32 {
    let toward = post.contact.xyz;
    let length = post.contact.w;
    let fade = 1.0 - smoothstep(post.contact_fade.x, post.contact_fade.y, depth);
    // Facing away from the sun, the surface's own shading is dark already.
    if (length <= 0.0 || fade <= 0.0 || dot(n, toward) <= 0.0) {
        return 1.0;
    }
    // Off the surface by about a half-resolution pixel's footprint, so it does not shadow itself.
    let pixel_m = 2.0 * depth / (post.ao.y * f32(size.y));
    let start = p + n * pixel_m;
    let step = length / f32(CONTACT_STEPS);
    let bias = pixel_m + 0.002 * depth;
    for (var i = 0; i < CONTACT_STEPS; i = i + 1) {
        let q = start + toward * step * (f32(i) + dither);
        if (q.z > -0.05) {
            break;
        }
        let ndc = vec2<f32>(q.x * post.ao.x / -q.z, q.y * post.ao.y / -q.z);
        let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
            break;
        }
        let seen = textureLoad(tex_a, clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - 1), 0).w;
        let behind = -q.z - seen;
        if (behind > bias && behind < post.contact_fade.z + bias) {
            // Softer the further along the march it is blocked.
            let along = (f32(i) + dither) / f32(CONTACT_STEPS);
            return 1.0 - fade * (1.0 - along * along);
        }
    }
    return 1.0;
}

// 4×4 depth-aware box blur of the AO: removes the rotation pattern, keeps silhouettes.
@fragment
fn fs_ao_blur(in: FullOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(tex_a));
    let pixel = vec2<i32>(in.clip.xy);
    let center = textureLoad(tex_a, pixel, 0);
    var sum = vec2<f32>(0.0);
    var weight = 0.0;
    for (var y = -2; y < 2; y = y + 1) {
        for (var x = -2; x < 2; x = x + 1) {
            let t = textureLoad(tex_a, clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - 1), 0);
            let w = max(0.0, 1.0 - abs(t.g - center.g) / (0.04 * center.g + 0.02));
            sum = sum + t.rb * w;
            weight = weight + w;
        }
    }
    // Ambient occlusion and contact shadows alike.
    let blurred = select(center.rb, sum / weight, weight > 0.0);
    return vec4<f32>(blurred.x, center.g, blurred.y, 1.0);
}

// ---- bloom --------------------------------------------------------------------------------------

fn sample13(t: texture_2d<f32>, uv: vec2<f32>, first: bool) -> vec3<f32> {
    let px = 1.0 / vec2<f32>(textureDimensions(t));
    var taps = array<vec3<f32>, 13>();
    let offsets = array<vec2<f32>, 13>(
        vec2<f32>(-2.0, -2.0), vec2<f32>(0.0, -2.0), vec2<f32>(2.0, -2.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0),
        vec2<f32>(-2.0, 0.0), vec2<f32>(0.0, 0.0), vec2<f32>(2.0, 0.0),
        vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-2.0, 2.0), vec2<f32>(0.0, 2.0), vec2<f32>(2.0, 2.0),
    );
    for (var i = 0; i < 13; i = i + 1) {
        var c = textureSampleLevel(t, linear_sampler, uv + offsets[i] * px, 0.0).rgb;
        if (first) {
            c = bright(decode_hdr(c));
        }
        taps[i] = c;
    }
    // Linear levels use the fixed symmetric kernel directly: no box indexing, luminance
    // weights or normalisation. Each of the 13 taps contributes, including the lower middle.
    if (!first) {
        return taps[6] * 0.125
            + (taps[0] + taps[2] + taps[10] + taps[12]) * 0.03125
            + (taps[1] + taps[5] + taps[7] + taps[11]) * 0.0625
            + (taps[3] + taps[4] + taps[8] + taps[9]) * 0.125;
    }
    // Five overlapping 2×2 boxes (Jimenez, "Next generation post processing in Call of Duty").
    // On the first level each box is weighted by 1 / (1 + luma): one firefly cannot flood it.
    let boxes = array<vec4<f32>, 5>(
        vec4<f32>(3.0, 4.0, 8.0, 9.0), vec4<f32>(0.0, 1.0, 5.0, 6.0), vec4<f32>(1.0, 2.0, 6.0, 7.0),
        vec4<f32>(5.0, 6.0, 10.0, 11.0), vec4<f32>(6.0, 7.0, 11.0, 12.0),
    );
    let box_weights = array<f32, 5>(0.5, 0.125, 0.125, 0.125, 0.125);
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var b = 0; b < 5; b = b + 1) {
        let k = boxes[b];
        let c = (taps[i32(k.x)] + taps[i32(k.y)] + taps[i32(k.z)] + taps[i32(k.w)]) * 0.25;
        let w = box_weights[b] / (1.0 + dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)));
        sum = sum + c * w;
        total = total + w;
    }
    return sum / total;
}

@fragment
fn fs_bloom_first(in: FullOut) -> @location(0) vec4<f32> {
    return vec4<f32>(sample13(tex_a, in.uv, true), 1.0);
}

@fragment
fn fs_bloom_down(in: FullOut) -> @location(0) vec4<f32> {
    return vec4<f32>(sample13(tex_a, in.uv, false), 1.0);
}

// Upsample the coarser level `tex_a` with a 3×3 tent and add this level's own `tex_b`.
@fragment
fn fs_bloom_up(in: FullOut) -> @location(0) vec4<f32> {
    let px = 1.0 / vec2<f32>(textureDimensions(tex_a));
    var sum = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let w = (2.0 - abs(f32(x))) * (2.0 - abs(f32(y))) / 16.0;
            sum = sum + w * textureSampleLevel(tex_a, linear_sampler, in.uv + vec2<f32>(f32(x), f32(y)) * px, 0.0).rgb;
        }
    }
    let own = textureSampleLevel(tex_b, linear_sampler, in.uv, 0.0).rgb;
    return vec4<f32>(sum + own, 1.0);
}

// ---- composite ----------------------------------------------------------------------------------

// The exposure the picture is drawn at: the grade's, times the eye's correction (the tier's lens).
fn exposure() -> f32 {
    return post.a.x * exposure_correction();
}

// The share of `light` that blooms: what is brighter than the threshold once exposed, eased in
// over a soft knee below it (a quadratic, so nothing starts glowing at a hard edge). The rest stays
// where it is, so lanterns at dusk glow while a sunlit wall does not.
fn bright(light: vec3<f32>) -> vec3<f32> {
    let threshold = post.lens.x;
    if (threshold <= 0.0) {
        return light;
    }
    let l = luma(light) * exposure();
    let knee = max(threshold * post.lens.y, 1e-4);
    var soft = clamp(l - threshold + knee, 0.0, 2.0 * knee);
    soft = soft * soft / (4.0 * knee);
    return light * (max(soft, l - threshold) / max(l, 1e-5));
}

// Linear light as sRGB: integra_math::color's `linear_to_srgb`, clamped to 0..1 first (render's
// lib.rs tests hold every shader's copy to this text).
fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let l = saturate(c);
    return select(1.055 * pow(l, vec3<f32>(1.0 / 2.4)) - 0.055, l * 12.92, l <= vec3<f32>(0.0031308));
}

fn scene_at(uv: vec2<f32>) -> vec3<f32> {
    return decode_hdr(textureSampleLevel(tex_a, linear_sampler, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb);
}

fn hash1(x: f32) -> f32 {
    return fract(sin(x * 127.1 + 311.7) * 43758.5453);
}

// The scene streaming away from where the motion heads: taps along the line from the focus,
// red and blue pulled apart along it. How far it streams grows with the distance from the point
// kept sharp (the character), never from the focus: moving across the view puts the focus off to
// one side, and the character must stay crisp wherever it is.
fn rushing(uv: vec2<f32>, amount: f32, flash: f32) -> vec3<f32> {
    let focus = post.speed.yz;
    let keep = post.rush.zw;
    let size = vec2<f32>(textureDimensions(tex_a));
    let wide = vec2<f32>(size.x / max(size.y, 1.0), 1.0);
    let d = uv - focus;
    let along = length(d);
    let dir = d / max(along, 1e-4);
    let edge = smoothstep(0.16, 0.7, length((uv - keep) * wide));
    let span = min(along, 0.6) * edge;
    let reach = (0.11 * amount + 0.06 * flash) * span;
    let split = (0.005 * amount + 0.012 * flash) * span;
    let taps = 7;
    var sum = vec3<f32>(0.0);
    for (var i = 0; i < taps; i = i + 1) {
        // Centred on the pixel, so the picture does not shift as it smears.
        let t = (f32(i) / f32(taps - 1) - 0.5) * reach;
        let at = uv - dir * t;
        sum = sum + vec3<f32>(scene_at(at + dir * split).r, scene_at(at).g, scene_at(at - dir * split).b);
    }
    return sum / f32(taps);
}

// Anime speed lines: thin wedges round the focus, each a band of angle that carries a line or not,
// starting at its own distance from the focus (and never near the point kept sharp), redrawn
// twelve times a second (drawn, not filmed).
fn speed_lines(uv: vec2<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(tex_a));
    let wide = vec2<f32>(size.x / max(size.y, 1.0), 1.0);
    let p = (uv - post.speed.yz) * wide;
    let r = min(length(p), length((uv - post.rush.zw) * wide));
    let around = atan2(p.y, p.x) / 6.2831853 + 0.5;
    let bands = 150.0;
    let band = floor(around * bands);
    let within = fract(around * bands);
    let frame = floor(post.rush.y * 12.0);
    let seed = band * 1.618 + frame * 37.0;
    let carries = step(0.72, hash1(seed));
    let width = 0.12 + 0.35 * hash1(seed + 5.3);
    let core = 1.0 - smoothstep(0.0, width, abs(within - 0.5) * 2.0);
    let start = 0.3 + 0.28 * hash1(seed + 9.1);
    let reach = smoothstep(start, start + 0.2, r);
    return carries * core * reach;
}

// ---- engulfed, and time slowed ----------------------------------------------------------------
//
// Both are worked out on `p`: the pixel's offset from the centre of the screen in screen heights,
// so round things stay round; `reach` is the distance from the centre to a corner.

fn turned(p: vec2<f32>, angle: f32) -> vec2<f32> {
    let c = cos(angle);
    let s = sin(angle);
    return vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);
}

// A ripple going out from the centre, `ripple` 0..1 of its way: xy, how far it bends the picture
// at `p` (out from its front, in from its back, like a lens), z its thin bright edge. Nothing at 0
// and at 1.
fn shock(p: vec2<f32>, ripple: f32, reach: f32, px: f32) -> vec3<f32> {
    if (ripple <= 0.0 || ripple >= 1.0) {
        return vec3<f32>(0.0);
    }
    let r = length(p);
    let front = ripple * (reach + 0.15);
    let width = 0.035 + 0.06 * ripple;
    let x = (r - front) / width;
    let fade = smoothstep(0.0, 0.06, ripple) * (1.0 - ripple) * (1.0 - ripple);
    let bend = x * exp(-x * x) * width * 0.7 * fade;
    let e = (r - front - 0.35 * width) / max(0.003, 1.2 * px);
    return vec3<f32>(p / max(r, 1e-4) * bend, exp(-e * e) * fade);
}

// How much of the engulfing tint holds at `p`: closed in from the rim by its amount (an uneven
// front curling round as it comes, a shadow along it), given back from the centre by its release.
// y: the release front's glint, z: the shadow along the front closing in.
fn engulf_hold(p: vec2<f32>, reach: f32) -> vec3<f32> {
    let amount = post.engulf.w;
    let release = post.engulf2.x;
    let t = post.rush.y;
    let r = length(p);
    let rn = r / reach;
    let a = atan2(p.y, p.x);
    let wobble = 0.035 * sin(a * 5.0 + rn * 6.0 - t * 0.7) + 0.02 * sin(a * 3.0 - t * 0.45);
    let front = 1.15 - 1.45 * amount + wobble;
    let cover = smoothstep(front - 0.07, front + 0.07, rn);
    let x = (rn - front) / 0.05;
    let shade = exp(-x * x) * smoothstep(0.0, 0.05, amount);
    let back = release * 1.3 - 0.12 + 0.006 * sin(a * 4.0 + t * 1.3);
    let kept = smoothstep(back - 0.03, back + 0.03, rn);
    let d = (rn - back) * reach;
    let glint = (exp(-d * d / 0.00001) + 0.35 * exp(-d * d / 0.0006)) * smoothstep(0.0, 0.04, release);
    return vec3<f32>(cover * kept, cover * glint, shade * kept);
}

// The picture swirling slowly round the centre as far as the engulfing tint holds (more towards the
// rim, breathing) and rippling outward.
fn engulf_warp(p: vec2<f32>, held: f32, reach: f32) -> vec2<f32> {
    let t = post.rush.y;
    let r = length(p);
    let rn = r / reach;
    let angle = held * (0.03 + 0.14 * smoothstep(0.05, 1.0, rn)) * (0.7 + 0.3 * sin(t * 0.8));
    let q = turned(p, angle);
    let wave = held * (0.003 + 0.004 * rn) * sin(r * 34.0 - t * 1.7);
    return q + q / max(r, 1e-4) * wave;
}

// The tint and black: what was bright turns the tint (the brightest a little paler), what was dark
// black, with more contrast between them.
fn duotone(c: vec3<f32>, tint: vec3<f32>) -> vec3<f32> {
    let l = sqrt(max(luma(c), 0.0));
    let v = smoothstep(0.1, 0.8, l);
    let pale = mix(tint, vec3<f32>(1.0), 0.45);
    return mix(tint * v * v, pale, 0.45 * smoothstep(0.75, 1.0, l));
}

// Time slowed: the scene pulled softly towards the centre at the rim (a short blur along the line
// to the centre that leaves the middle sharp), its colours fringing apart along it, breathing.
// One tap per step, each step weighting red and blue to either end of the blur.
fn slowing(uv: vec2<f32>, rn: f32, amount: f32) -> vec3<f32> {
    let d = uv - 0.5;
    let reach = amount * 0.09 * smoothstep(0.3, 1.0, rn);
    let split = 0.6 + 0.3 * sin(post.rush.y * 1.9);
    let taps = 8;
    var sum = vec3<f32>(0.0);
    for (var i = 0; i < taps; i = i + 1) {
        // Centred on the pixel, so the picture does not shift as it smears.
        let u = f32(i) / f32(taps - 1) * 2.0 - 1.0;
        let w = vec3<f32>(1.0 + split * u, 1.0, 1.0 - split * u);
        sum = sum + w * scene_at(uv - d * (0.5 * reach * u));
    }
    return sum / f32(taps);
}

// Time slowed, in colour (never drained to grey): the shadows lean into the tint, the rim glows
// with it, breathing, rather than darkening, and faint rings of it drift in from the rim towards
// the middle, slow as the time they show. The middle keeps its colours as they are.
fn slowed_colour(c: vec3<f32>, rn: f32, slow: f32) -> vec3<f32> {
    let tint = post.slow_tint.rgb;
    let t = post.rush.y;
    let l = luma(c);
    let shade = 1.0 - smoothstep(0.0, 0.45, l);
    var out = mix(c, c * 0.7 + tint * (0.1 + 0.25 * l), slow * 0.45 * shade);
    let rim = smoothstep(0.42, 1.05, rn);
    let breath = 0.85 + 0.15 * sin(t * 2.3);
    out = mix(out, out * 0.55 + tint * (0.16 + 0.45 * l) * breath, clamp(slow * rim * 0.85, 0.0, 1.0));
    let f = fract(rn * 5.0 + t * 0.22);
    let ring = 1.0 - smoothstep(0.0, 0.05, min(f, 1.0 - f));
    return out + mix(tint, vec3<f32>(1.0), 0.4) * (ring * rim * slow * 0.07);
}

// ---- blows landing, and being struck from one side -------------------------------------------
//
// An `ImpactPulse` is worked out on its offset from where it lands, in screen heights.

// How far each part of a blow reaches, as shares of its radius: the glow's soft fall-off, the
// ring's width (narrow as it sets out, wider as it spreads), the colour split's reach.
const IMPACT_GLOW_REACH: f32 = 0.55;
const IMPACT_RING_WIDTH: f32 = 0.07;
const IMPACT_RING_SPREAD: f32 = 0.1;
const IMPACT_SPLIT_REACH: f32 = 0.8;
// How hard the ring bends the picture, in ring widths, and the colour split at its strongest, in
// screen heights.
const IMPACT_BEND: f32 = 0.6;
const IMPACT_SPLIT: f32 = 0.012;
// The glow: light added in the tint, and the picture lifted towards it (graded, display-linear).
const IMPACT_GLOW: f32 = 0.35;
const IMPACT_LIFT: f32 = 0.6;
const IMPACT_GLINT: f32 = 0.35;

// Blow `i` at `uv`: xy how far its ring bends the picture (uv), z its glow, w its ring's edge.
fn impact_shape(i: u32, uv: vec2<f32>, wide: vec2<f32>, px: f32) -> vec4<f32> {
    let place = post.impacts[i * 2u];
    let amount = place.w;
    if (amount <= 0.0) {
        return vec4<f32>(0.0);
    }
    let radius = max(place.z, 1e-4);
    let ring = post.impacts[i * 2u + 1u].w;
    let p = (uv - place.xy) * wide;
    let r = length(p);
    let x = r / (radius * IMPACT_GLOW_REACH);
    let glow = amount * exp(-x * x);
    var out = vec4<f32>(0.0, 0.0, glow, 0.0);
    if (ring > 0.0 && ring < 1.0) {
        let front = ring * radius;
        let width = radius * (IMPACT_RING_WIDTH + IMPACT_RING_SPREAD * ring);
        let k = (r - front) / width;
        let fade = amount * smoothstep(0.0, 0.08, ring) * (1.0 - ring);
        let bend = k * exp(-k * k) * width * IMPACT_BEND * fade;
        let e = (r - front) / max(0.25 * width, 1.5 * px);
        out = vec4<f32>(p / max(r, 1e-5) * bend / wide, glow, exp(-e * e) * fade);
    }
    return out;
}

// The colour split around blow `i` at `uv`: how far (uv) red is pulled out from where it landed
// (blue the other way).
fn impact_split(i: u32, uv: vec2<f32>, wide: vec2<f32>) -> vec2<f32> {
    let place = post.impacts[i * 2u];
    let chroma = post.impact_chroma[i] * place.w;
    if (chroma <= 0.0) {
        return vec2<f32>(0.0);
    }
    let p = (uv - place.xy) * wide;
    let r = length(p);
    let reach = max(place.z, 1e-4) * IMPACT_SPLIT_REACH;
    // Nothing at the very point, most part-way out, gone by its reach.
    let t = r / reach;
    let strength = smoothstep(0.0, 0.25, t) * (1.0 - smoothstep(0.5, 1.0, t));
    return p / max(r, 1e-5) * (chroma * IMPACT_SPLIT * strength) / wide;
}

// The arc of an `EdgePulse`: how much of it holds at `uv` (`p`: the offset from the centre in
// screen heights). It is centred on its direction and covers the directions within an angle of it
// (fading in from the cosine `EDGE_ARC_FROM` to the cosine `EDGE_ARC_TO`), and fades from the rim
// (`EDGE_RIM_FROM` of the way out) towards the centre.
const EDGE_ARC_FROM: f32 = 0.3;
const EDGE_ARC_TO: f32 = 0.85;
const EDGE_RIM_FROM: f32 = 0.45;
const EDGE_DARKEN: f32 = 0.55;
const EDGE_GLOW: f32 = 0.45;

fn edge_hold(uv: vec2<f32>, p: vec2<f32>) -> f32 {
    let amount = post.edge.z;
    if (amount <= 0.0) {
        return 0.0;
    }
    let toward = dot(p / max(length(p), 1e-5), post.edge.xy);
    let arc = smoothstep(EDGE_ARC_FROM, EDGE_ARC_TO, toward);
    // Distance from the centre where the screen's own rim is 1 (its corners further).
    let rim = smoothstep(EDGE_RIM_FROM, 1.05, length((uv - 0.5) * 2.0));
    return amount * arc * rim;
}

fn grade_color(color: vec3<f32>) -> vec3<f32> {
    if (FLAT) {
        // Graded by the scene already (`encode_hdr`).
        return color;
    }
    let exposed = color * exposure();
    let dim = night_dim(exposed, post.dim);
    if (post.balance.w > 0.5) {
        return linear_grade(exposed * post.balance.rgb * dim.rgb, dim.w, post.grade.y);
    }
    return look(night_grey(agx_base(exposed * post.balance.rgb * dim.rgb, post.grade.x), dim.w));
}

// Bloom, energy-conserving: the light that bloomed at this pixel (`bright`) is taken away and what
// the chain spread here from around it put back, a share of it by the bloom's strength.
fn with_bloom(c: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    if (post.a.y <= 0.0) {
        return c;
    }
    let bloom = textureSampleLevel(tex_b, linear_sampler, uv, 0.0).rgb / max(post.grade.w, 1.0);
    return max(c + (bloom - bright(c)) * post.a.y, vec3<f32>(0.0));
}

// The scene as the composite starts from it: its light at `uv`, and how much of the pixel it
// covers (1 but in an inset, whose scene is cleared to nothing: there its alpha, the light stored
// premultiplied by it, taken out again here).
fn scene_cover(uv: vec2<f32>) -> vec4<f32> {
    let stored = textureSampleLevel(tex_a, linear_sampler, uv, 0.0);
    if (post.output.w > 0.5) {
        let cover = saturate(stored.a);
        return vec4<f32>(decode_hdr(stored.rgb / max(cover, 1.0e-4)), cover);
    }
    return vec4<f32>(decode_hdr(stored.rgb), 1.0);
}

// The picture written: `color` clamped, dithered where the shader encodes it, and `cover` as its
// alpha, premultiplied in what is displayed (sRGB, as a page composites it: an sRGB target encodes
// what is written, so the premultiplied encoding is written decoded).
fn composite_output(color: vec3<f32>, pixel: vec2<f32>, cover: f32) -> vec4<f32> {
    var c = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
    if (post.a.z > 0.5) {
        c = srgb_encode(c);
        // Triangular dither of half a step against banding in 8-bit output.
        let r = fract(sin(dot(pixel, vec2<f32>(12.9898, 78.233))) * 43758.5453) + fract(sin(dot(pixel, vec2<f32>(39.3468, 11.135))) * 24634.6345) - 1.0;
        c = c + vec3<f32>(r / 255.0);
        return vec4<f32>(c * cover, cover);
    }
    if (cover < 1.0) {
        c = srgb_decode(srgb_encode(c) * cover);
    }
    return vec4<f32>(c, cover);
}

// The same grade, bloom and output, without the inactive screen-warping/effect programs.
@fragment
fn fs_composite_still(in: FullOut) -> @location(0) vec4<f32> {
    let scene = scene_cover(in.uv);
    var c = grade_color(with_bloom(scene.rgb, in.uv));
    // No vignette on the Flat path: its frames without a screen effect skip the composite.
    let d = in.uv - 0.5;
    let rim = select(dot(d, d) * 1.6, 0.0, FLAT);
    c = c * max(1.0 - post.grade.z * rim, 0.0);
    return composite_output(c, in.clip.xy, scene.a);
}

@fragment
fn fs_composite(in: FullOut) -> @location(0) vec4<f32> {
    let amount = post.speed.x;
    let flash = post.rush.x;
    let size = vec2<f32>(textureDimensions(tex_a));
    let wide = vec2<f32>(size.x / max(size.y, 1.0), 1.0);
    let px = 1.0 / max(size.y, 1.0);
    let p = (in.uv - 0.5) * wide;
    let reach = 0.5 * length(wide);
    let rn = length(p) / reach;
    let tint = post.engulf.rgb;
    let engulfing = post.engulf.w + post.engulf2.y > 0.001;
    let slow = post.slow.x;
    let slowing_on = slow + post.slow.y > 0.001;
    // Where the engulfing tint holds, its release front's glint and the shadow along the front closing
    // in; the ripples' bright edges.
    var hold = vec3<f32>(0.0);
    var edges = vec2<f32>(0.0);
    var uv = in.uv;
    if (engulfing || slowing_on) {
        var q = p;
        if (engulfing) {
            hold = engulf_hold(p, reach);
            q = engulf_warp(p, hold.x, reach);
        }
        let a = shock(p, post.engulf2.y, reach, px);
        let b = shock(p, post.slow.y, reach, px) * post.slow.z;
        edges = vec2<f32>(a.z, b.z);
        uv = (q - a.xy - b.xy) / wide + 0.5;
    }
    let blow_a = impact_shape(0u, in.uv, wide, px);
    let blow_b = impact_shape(1u, in.uv, wide, px);
    uv = uv - blow_a.xy - blow_b.xy;
    var c: vec3<f32>;
    var cover = 1.0;
    if (slow > 0.001) {
        c = slowing(uv, rn, slow);
    } else if (amount + flash > 0.001) {
        c = rushing(uv, amount, flash);
    } else {
        let scene = scene_cover(uv);
        c = scene.rgb;
        cover = scene.a;
    }
    // Colours split apart round where blows land.
    let split = impact_split(0u, in.uv, wide) + impact_split(1u, in.uv, wide);
    if (dot(split, split) > 0.0) {
        // On top of whatever the picture is already drawn with (a rush, time slowed), as a change.
        let here = scene_at(uv);
        c = max(c + vec3<f32>(scene_at(uv - split).r - here.r, 0.0, scene_at(uv + split).b - here.b), vec3<f32>(0.0));
    }
    c = grade_color(with_bloom(c, uv));
    // Where blows land, the picture lifts towards their tint, with the bright edge of each ring.
    for (var i = 0u; i < 2u; i = i + 1u) {
        let shape = select(blow_a, blow_b, i == 1u);
        let tint = post.impacts[i * 2u + 1u].rgb;
        c = c + (tint * IMPACT_GLOW + c * tint * IMPACT_LIFT) * shape.z + tint * (IMPACT_GLINT * shape.w);
    }
    // Struck from one side: that side's rim darkens into the arc's colour.
    let edge = edge_hold(in.uv, p);
    c = mix(c, c * (1.0 - EDGE_DARKEN) + post.edge_tint.rgb * EDGE_GLOW, edge);
    // Vignette: a gentle fall-off towards the corners, closing in with speed (tunnel vision), and
    // a jolt's flash of colour round the rim.
    let d = in.uv - 0.5;
    let rim = dot(d, d) * 1.6;
    // No standing vignette on the Flat path (its frames without a screen effect skip the
    // composite); the tunnel of speed still closes in.
    c = c * max(1.0 - (select(post.grade.z, 0.0, FLAT) + 0.55 * amount) * rim, 0.0);
    c = mix(c, post.tint.rgb, clamp(flash * 0.35 * smoothstep(0.1, 0.5, rim), 0.0, 1.0));
    if (post.speed.w > 0.001) {
        c = mix(c, post.tint.rgb, clamp(speed_lines(in.uv) * post.speed.w * 0.65, 0.0, 1.0));
    }
    if (slow > 0.001) {
        c = slowed_colour(c, rn, slow);
    }
    if (slowing_on) {
        c = c + mix(post.slow_tint.rgb, vec3<f32>(1.0), 0.7) * (edges.y * 0.5);
    }
    if (engulfing) {
        // The tint and black where it holds, faint rings drifting outward through it, the release
        // front's glint and the ripple's edge.
        let held = hold.x;
        let f = fract(length(p) * 10.0 - post.rush.y * 0.15);
        let line = 1.0 - smoothstep(0.0015, 0.0015 + 1.5 * px, min(f, 1.0 - f) * 0.1);
        // Through grey on the way, so no third colour shows where it is coming in.
        let duo = duotone(c, tint);
        c = mix(c, vec3<f32>(luma(c)), smoothstep(0.0, 0.6, held));
        c = mix(c, duo, smoothstep(0.2, 1.0, held));
        c = c * (1.0 - 0.35 * line * held) * (1.0 - 0.7 * hold.z) + tint * (0.08 * line * held);
        c = c + mix(tint, vec3<f32>(1.0), 0.6) * (hold.y + 0.6 * edges.x);
    }
    return composite_output(c, in.clip.xy, cover);
}

// Still images: running sum of jittered frames (tex_a: this frame, tex_b: the sum so far).
@fragment
fn fs_accumulate(in: FullOut) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.clip.xy);
    let frame = textureLoad(tex_a, pixel, 0).rgb;
    let sum = textureLoad(tex_b, pixel, 0).rgb;
    return vec4<f32>(sum + frame * post.a.w, 1.0);
}

@fragment
fn fs_copy(in: FullOut) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.clip.xy);
    var c = textureLoad(tex_a, pixel, 0).rgb;
    if (post.output.x > 0.5) {
        c = srgb_encode(c);
    }
    return vec4<f32>(c, 1.0);
}

// ---- depth of field (still images) --------------------------------------------------------------

// Blur radius in pixels of what lies `depth` metres away: a thin lens's circle of confusion,
// growing with the distance from the focus relative to the depth, capped.
fn defocus(depth: f32, height: f32) -> f32 {
    let blur = post.lens.w * height / 1080.0 * abs(depth - post.lens.z) / max(depth, 1e-3);
    return min(blur, 24.0);
}

// A gathered disc (a golden-angle spiral) of the HDR image (`tex_a`), as wide as this pixel's
// circle of confusion; each tap counts as far as its own circle reaches back here, so what is in
// focus does not smear into the blur around it. Depths are the prepass's (`tex_b`, half
// resolution, view depth in w).
@fragment
fn fs_dof(in: FullOut) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(tex_a));
    let half = vec2<i32>(textureDimensions(tex_b));
    let depth_at = depth_seen(in.uv, half);
    let radius = defocus(depth_at, size.y);
    var sum = decode_hdr(textureLoad(tex_a, vec2<i32>(in.clip.xy), 0).rgb);
    if (radius < 0.5) {
        return reencode_hdr(sum);
    }
    var weight = 1.0;
    let taps = 32;
    for (var i = 0; i < taps; i = i + 1) {
        let r = sqrt((f32(i) + 0.5) / f32(taps));
        let angle = f32(i) * 2.39996323;
        let offset = vec2<f32>(cos(angle), sin(angle)) * r * radius;
        let uv = in.uv + offset / size;
        let reach = defocus(depth_seen(uv, half), size.y);
        let w = clamp(reach - r * radius + 1.0, 0.0, 1.0);
        let pixel = clamp(vec2<i32>(in.clip.xy + offset), vec2<i32>(0), vec2<i32>(size) - 1);
        sum = sum + decode_hdr(textureLoad(tex_a, pixel, 0).rgb) * w;
        weight = weight + w;
    }
    return reencode_hdr(sum / weight);
}

fn depth_seen(uv: vec2<f32>, half: vec2<i32>) -> f32 {
    let pixel = clamp(vec2<i32>(uv * vec2<f32>(half)), vec2<i32>(0), half - 1);
    return textureLoad(tex_b, pixel, 0).w;
}

// ---- render scale: upscale and sharpen ---------------------------------------------------------
//
// A picture drawn below the output's resolution (`tex_a`, display encoded) is brought up to it by
// an edge-adaptive upscale after AMD's FSR 1 EASU: twelve taps round the source position, weighted
// by a Lanczos-like kernel stretched along the local edge (found from the taps' luma gradients) and
// clamped to the four nearest, so edges stay crisp without ringing. Drawn above it (a supersampled
// picture), four bilinear taps over each output pixel's footprint average it down instead.

fn easu_luma(c: vec3<f32>) -> f32 {
    return c.g + 0.5 * (c.r + c.b);
}

fn easu_tap(pixel: vec2<i32>, size: vec2<i32>) -> vec3<f32> {
    return textureLoad(tex_a, clamp(pixel, vec2<i32>(0), size - 1), 0).rgb;
}

// One corner of the 2×2 quad round the source position: its edge direction and how strongly it
// is an edge, from the cross of lumas round it (a above, b left, c itself, d right, e below),
// added in with its bilinear weight `w`.
fn easu_corner(w: f32, a: f32, b: f32, c: f32, d: f32, e: f32, acc: ptr<function, vec3<f32>>) {
    let dir_x = d - b;
    let len_x = clamp(abs(dir_x) / max(max(abs(d - c), abs(c - b)), 1e-5), 0.0, 1.0);
    let dir_y = e - a;
    let len_y = clamp(abs(dir_y) / max(max(abs(e - c), abs(c - a)), 1e-5), 0.0, 1.0);
    *acc = *acc + vec3<f32>(dir_x * w, dir_y * w, (len_x * len_x + len_y * len_y) * w);
}

fn easu_weight(offset: vec2<f32>, dir: vec2<f32>, len2: vec2<f32>, lob: f32, clip: f32) -> f32 {
    var v = vec2<f32>(offset.x * dir.x + offset.y * dir.y, -offset.x * dir.y + offset.y * dir.x) * len2;
    let d2 = min(dot(v, v), clip);
    var wb = 0.4 * d2 - 1.0;
    var wa = lob * d2 - 1.0;
    wb = wb * wb;
    wa = wa * wa;
    return (1.5625 * wb - 0.5625) * wa;
}

@fragment
fn fs_upscale(in: FullOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(tex_a));
    let out_size = in.clip.xy / in.uv;
    let scale = vec2<f32>(size) / out_size;
    if (scale.x > 1.0 || scale.y > 1.0) {
        var sum = vec3<f32>(0.0);
        for (var i = 0; i < 4; i = i + 1) {
            let corner = vec2<f32>(f32(i & 1), f32(i >> 1u)) - 0.5;
            sum = sum + textureSampleLevel(tex_a, linear_sampler, in.uv + corner * 0.5 / out_size, 0.0).rgb;
        }
        return vec4<f32>(sum * 0.25, 1.0);
    }
    let source = in.clip.xy * scale - 0.5;
    let base = floor(source);
    let fp = source - base;
    let f0 = vec2<i32>(base);
    let b = easu_tap(f0 + vec2<i32>(0, -1), size);
    let c = easu_tap(f0 + vec2<i32>(1, -1), size);
    let e = easu_tap(f0 + vec2<i32>(-1, 0), size);
    let f = easu_tap(f0, size);
    let g = easu_tap(f0 + vec2<i32>(1, 0), size);
    let h = easu_tap(f0 + vec2<i32>(2, 0), size);
    let i = easu_tap(f0 + vec2<i32>(-1, 1), size);
    let j = easu_tap(f0 + vec2<i32>(0, 1), size);
    let k = easu_tap(f0 + vec2<i32>(1, 1), size);
    let l = easu_tap(f0 + vec2<i32>(2, 1), size);
    let n = easu_tap(f0 + vec2<i32>(0, 2), size);
    let o = easu_tap(f0 + vec2<i32>(1, 2), size);
    let lb = easu_luma(b);
    let lc = easu_luma(c);
    let le = easu_luma(e);
    let lf = easu_luma(f);
    let lg = easu_luma(g);
    let lh = easu_luma(h);
    let li = easu_luma(i);
    let lj = easu_luma(j);
    let lk = easu_luma(k);
    let ll = easu_luma(l);
    let ln = easu_luma(n);
    let lo = easu_luma(o);
    var acc = vec3<f32>(0.0);
    easu_corner((1.0 - fp.x) * (1.0 - fp.y), lb, le, lf, lg, lj, &acc);
    easu_corner(fp.x * (1.0 - fp.y), lc, lf, lg, lh, lk, &acc);
    easu_corner((1.0 - fp.x) * fp.y, lf, li, lj, lk, ln, &acc);
    easu_corner(fp.x * fp.y, lg, lj, lk, ll, lo, &acc);
    var dir = acc.xy;
    let dir_r = dot(dir, dir);
    dir = select(dir * inverseSqrt(dir_r), vec2<f32>(1.0, 0.0), dir_r < 1.0 / 32768.0);
    var len = acc.z * 0.5;
    len = len * len;
    let stretch = dot(dir, dir) / max(abs(dir.x), abs(dir.y));
    let len2 = vec2<f32>(1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len);
    let lob = 0.5 + (0.25 - 0.04 - 0.5) * len;
    let clip = 1.0 / lob;
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    let taps = array<vec3<f32>, 12>(b, c, e, f, g, h, i, j, k, l, n, o);
    let at = array<vec2<f32>, 12>(
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 0.0), vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0), vec2<f32>(2.0, 0.0), vec2<f32>(-1.0, 1.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0), vec2<f32>(2.0, 1.0), vec2<f32>(0.0, 2.0), vec2<f32>(1.0, 2.0),
    );
    for (var t = 0; t < 12; t = t + 1) {
        let w = easu_weight(at[t] - fp, dir, len2, lob, clip);
        sum = sum + taps[t] * w;
        weight = weight + w;
    }
    let lo_c = min(min(f, g), min(j, k));
    let hi_c = max(max(f, g), max(j, k));
    return vec4<f32>(clamp(sum / max(weight, 1e-5), lo_c, hi_c), 1.0);
}

// Contrast-adaptive sharpening after FSR 1's RCAS: a five-tap cross whose negative lobe is as
// strong as the neighbourhood allows without clipping, scaled by the sharpening asked for.
@fragment
fn fs_sharpen(in: FullOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(tex_a));
    let p = vec2<i32>(in.clip.xy);
    let b = textureLoad(tex_a, clamp(p + vec2<i32>(0, -1), vec2<i32>(0), size - 1), 0).rgb;
    let d = textureLoad(tex_a, clamp(p + vec2<i32>(-1, 0), vec2<i32>(0), size - 1), 0).rgb;
    let e = textureLoad(tex_a, p, 0).rgb;
    let f = textureLoad(tex_a, clamp(p + vec2<i32>(1, 0), vec2<i32>(0), size - 1), 0).rgb;
    let h = textureLoad(tex_a, clamp(p + vec2<i32>(0, 1), vec2<i32>(0), size - 1), 0).rgb;
    var c = e;
    if (post.output.z > 0.0) {
        let mn = min(min(b, d), min(f, h));
        let mx = max(max(b, d), max(f, h));
        let hit_min = min(mn, e) / max(4.0 * mx, vec3<f32>(1e-5));
        let hit_max = (1.0 - max(mx, e)) / min(4.0 * mn - 4.0, vec3<f32>(-1e-5));
        let lobes = max(-hit_min, hit_max);
        let lobe = max(-0.1875, min(max(lobes.r, max(lobes.g, lobes.b)), 0.0)) * post.output.z;
        c = clamp((lobe * (b + d + f + h) + e) / (4.0 * lobe + 1.0), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if (post.output.y > 0.5) {
        c = srgb_decode(c);
    }
    return vec4<f32>(c, 1.0);
}

// sRGB as linear light: integra_math::color's `srgb_to_linear`, clamped to 0..1 first (render's
// lib.rs tests hold every shader's copy to this text).
fn srgb_decode(c: vec3<f32>) -> vec3<f32> {
    let s = saturate(c);
    return select(pow((s + 0.055) / 1.055, vec3<f32>(2.4)), s / 12.92, s <= vec3<f32>(0.04045));
}
