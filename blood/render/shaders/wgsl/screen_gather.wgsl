// The light of what is on screen, gathered at half resolution (light/screen_light.blood): how much of its
// hemisphere the surfaces round a point hide (ambient occlusion), and the light the last frame's
// picture shows on them, which they throw onto it in that hidden sky's place (Therrien, Levesque
// and Gilet, "Screen Space Indirect Lighting with Visibility Bitmask"). A few slices through the
// view ray are walked both ways across the prepass's depth; each sample covers the arc between its
// front and what lies a little behind it, marked in 32 bits evenly spaced in the cosine-weighted
// hemisphere, and only what an arc newly covers counts, so light passes behind thin things and
// nothing is counted twice. Then the picture kept for the next frame, and its levels.

struct Gather {
    // x, y: the projection's scales; z: how far occlusion darkens, metres; w: its strength (the
    // power the visibility is raised to; 0: no occlusion drawn).
    lens: vec4<f32>,
    // View space → clip space as the last picture was seen.
    previous: mat4x4<f32>,
    // Contact shadows (contact.wgsl): the way to the sun in view space and how far they march; the
    // depths they fade between and the thickness of what blocks them.
    contact: vec4<f32>,
    contact_fade: vec4<f32>,
    // x: how far light is gathered from, metres; y: slices; z: steps each way along one; w: 1 while
    // there is a last picture.
    reach: vec4<f32>,
    // x: what turns the slices from frame to frame, 0..1 (0 without temporal anti-aliasing); y: how
    // thick a surface is taken to be, metres.
    turn: vec4<f32>,
};

@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var light_sampler: sampler;
@group(0) @binding(3) var<uniform> gather: Gather;

struct FullOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) index: u32) -> FullOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: FullOut;
    out.clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

struct Gathered {
    // r: how open the point is (1 all of it), g: its view depth, b: contact shadow.
    @location(0) occlusion: vec4<f32>,
    // rgb: the light bounced onto it (irradiance / π), a: its view depth.
    @location(1) bounce: vec4<f32>,
};

const FAR: f32 = 900.0;
const HALF_PI: f32 = 1.5707963;
// The brightest stored light a sample throws: one pixel of a lamp is not a floodlight.
const BRIGHTEST: f32 = 0.95;

fn arc_bits(low: f32, high: f32, nudge: f32) -> u32 {
    let first = clamp(floor(low * 32.0 + nudge), 0.0, 32.0);
    let to = clamp(floor(high * 32.0 + nudge), 0.0, 32.0);
    let count = u32(max(to - first, 0.0));
    if (count == 0u || first >= 32.0) {
        return 0u;
    }
    let run = select((1u << count) - 1u, 0xffffffffu, count >= 32u);
    return run << u32(first);
}

@fragment
fn fs_gather(in: FullOut) -> Gathered {
    let size = vec2<i32>(textureDimensions(tex_a));
    let pixel = vec2<i32>(in.clip.xy);
    let g = textureLoad(tex_a, pixel, 0);
    let depth = g.w;
    if (depth > FAR) {
        return Gathered(vec4<f32>(1.0, depth, 1.0, 1.0), vec4<f32>(0.0, 0.0, 0.0, depth));
    }
    let n = normalize(g.xyz);
    let lens = gather.lens.xy;
    let p = view_position(in.uv, depth, lens);
    let v = normalize(-p);
    let even = bayer4(pixel);
    let contact = contact_shadow(
        tex_a, gather.contact, gather.contact_fade.xyz, lens, p, n, depth, size, even);
    let dither = fract(even + gather.turn.x);
    let stagger = fract(bayer4(pixel.yx + vec2<i32>(1, 2)) + 0.03125 + gather.turn.x * 1.618);
    let px_per_m = lens.y * 0.5 * f32(size.y) / depth;
    let span = min(gather.reach.x * px_per_m, 0.4 * f32(size.y));
    let slices = i32(gather.reach.y);
    let steps = i32(gather.reach.z);
    let thick = gather.turn.y + 0.02 * depth;
    let near = gather.lens.z;
    var hidden = 0.0;
    var light = vec3<f32>(0.0);
    var total = 0.0;
    for (var s = 0; s < slices; s = s + 1) {
        let phi = (f32(s) + dither) / f32(slices) * 3.14159265;
        let way = vec2<f32>(cos(phi), sin(phi));
        let across = vec3<f32>(way, 0.0);
        let axis = normalize(cross(across, v));
        let flat_n = n - axis * dot(n, axis);
        let weight = length(flat_n);
        if (weight < 1e-3) {
            continue;
        }
        let toward = across - v * dot(across, v);
        let lean = sign(dot(toward, flat_n)) * acos(clamp(dot(flat_n, v) / weight, -1.0, 1.0));
        total = total + weight;
        var mask = 0u;
        for (var k = 0; k < steps * 2; k = k + 1) {
            let side = select(-1.0, 1.0, (k & 1) == 1);
            let j = f32(k / 2);
            let t = (j + stagger) / f32(steps);
            let out = max(t * t * span, j + 1.0);
            let at = in.clip.xy + side * vec2<f32>(way.x, -way.y) * out;
            let q_pixel = vec2<i32>(floor(at));
            if (any(q_pixel < vec2<i32>(0)) || any(q_pixel >= size)) {
                continue;
            }
            let h = textureLoad(tex_a, q_pixel, 0);
            if (h.w > FAR) {
                continue;
            }
            let q = view_position((vec2<f32>(q_pixel) + 0.5) / vec2<f32>(size), h.w, lens);
            let to = q - p;
            let far_off = length(to);
            if (far_off < 1e-3) {
                continue;
            }
            let front = acos(clamp(dot(to / far_off, v), -1.0, 1.0));
            let back = acos(clamp(dot(normalize(to - v * thick), v), -1.0, 1.0));
            let a = 0.5 + 0.5 * sin(clamp(side * front - lean, -HALF_PI, HALF_PI));
            let b = 0.5 + 0.5 * sin(clamp(side * back - lean, -HALF_PI, HALF_PI));
            let bits = arc_bits(min(a, b), max(a, b), stagger);
            let fresh = bits & ~mask;
            mask = mask | bits;
            if (fresh == 0u) {
                continue;
            }
            let share = f32(countOneBits(fresh)) / 32.0 * weight;
            hidden = hidden + share * (1.0 - smoothstep(near * 0.35, near, far_off));
            if (gather.reach.w > 0.5) {
                let last = gather.previous * vec4<f32>(q, 1.0);
                let uv = last.xy / max(last.w, 1e-4) * vec2<f32>(0.5, -0.5) + 0.5;
                if (last.w > 0.0 && all(uv > vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0))) {
                    let level = clamp(log2(max(2.0 * out / f32(steps), 1.0)) - 0.5, 0.0, 5.0);
                    let stored = clamp(textureSampleLevel(tex_b, light_sampler, uv, level).rgb, vec3<f32>(0.0), vec3<f32>(BRIGHTEST));
                    // Only the side of it that is seen shines this way.
                    let faces = smoothstep(-0.05, 0.25, dot(normalize(h.xyz), -to / far_off));
                    light = light + stored / (1.0 - max(stored.r, max(stored.g, stored.b))) * (share * faces);
                }
            }
        }
    }
    total = max(total, 1e-3);
    let open = clamp(1.0 - hidden / total, 0.0, 1.0);
    return Gathered(
        vec4<f32>(select(1.0, pow(open, max(gather.lens.w, 1e-3)), gather.lens.w > 0.0), depth, contact, 1.0),
        vec4<f32>(light / total, depth),
    );
}

// 4×4 depth-aware box blur of both: averages the slices' pattern away, keeps silhouettes.
@fragment
fn fs_smooth(in: FullOut) -> Gathered {
    let size = vec2<i32>(textureDimensions(tex_a));
    let pixel = vec2<i32>(in.clip.xy);
    let centre = textureLoad(tex_a, pixel, 0);
    var sum = vec2<f32>(0.0);
    var light = vec3<f32>(0.0);
    var weight = 0.0;
    for (var y = -2; y < 2; y = y + 1) {
        for (var x = -2; x < 2; x = x + 1) {
            let at = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - 1);
            let t = textureLoad(tex_a, at, 0);
            let w = max(0.0, 1.0 - abs(t.g - centre.g) / (0.04 * centre.g + 0.02));
            sum = sum + t.rb * w;
            light = light + textureLoad(tex_b, at, 0).rgb * w;
            weight = weight + w;
        }
    }
    // (The pixel itself always weighs 1.)
    let inverse = 1.0 / max(weight, 1.0);
    return Gathered(
        vec4<f32>(sum.x * inverse, centre.g, sum.y * inverse, 1.0),
        vec4<f32>(light * inverse, centre.g),
    );
}

// Four bilinear taps round `uv` of `tex_a`, a quarter of a texel written apart: a box over all it
// covers. `px`: a texel written, in uv.
fn boxed(uv: vec2<f32>, px: vec2<f32>) -> vec3<f32> {
    let o = px * 0.25;
    return 0.25 * (textureSampleLevel(tex_a, light_sampler, uv + vec2<f32>(-o.x, -o.y), 0.0).rgb
        + textureSampleLevel(tex_a, light_sampler, uv + vec2<f32>(o.x, -o.y), 0.0).rgb
        + textureSampleLevel(tex_a, light_sampler, uv + vec2<f32>(-o.x, o.y), 0.0).rgb
        + textureSampleLevel(tex_a, light_sampler, uv + vec2<f32>(o.x, o.y), 0.0).rgb);
}

// The picture kept for the next frame, as it is stored (compressed, so a bright pixel does not
// flood what is averaged with it), and each of its levels from the one before. Nothing that is not
// finite goes in: it would come back round every frame after.
@fragment
fn fs_picture(in: FullOut) -> @location(0) vec4<f32> {
    let c = boxed(in.uv, fwidth(in.uv));
    let special = (bitcast<vec3<u32>>(c) & vec3<u32>(0x7f800000u)) == vec3<u32>(0x7f800000u);
    return vec4<f32>(clamp(select(c, vec3<f32>(0.0), special), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
