// Screen-space ambient occlusion and contact shadows, from the view normals and depths of the prepass
// at half the scene's resolution, and the blur both go through.
//
// Occlusion is how much of a surface's hemisphere, weighted by the cosine, is shut within `post.ao.z`
// metres. It is integrated slice by slice through the view vector as ground-truth ambient occlusion
// is (Jimenez, Wu, Pesce, Jarabo, "Practical Realtime Strategies for Accurate Indirect Occlusion",
// 2016), but a slice keeps which of its directions are shut as a mask of 32 bits instead of two
// horizons (Therrien, Levesque, Gilet, "Screen Space Indirect Lighting with Visibility Bitmask",
// 2023): a sample shuts only the span between its front and its back, `THICKNESS` behind it, so light
// passes behind a post, a blade or a rail. The mask's bits lie evenly over the sines of the angles from
// the normal, so each is as much of the cosine's weight as the next and no angle need be worked out;
// how near the view vector it lies, where the slices crowd together, is weighed by fours when they are
// counted. Each pixel takes its own turn of the slices and offset along them from a 4×4 pattern, which
// the blur averages away.

// Samples along each side of a pixel's slice.
const STEPS: i32 = 8;
// How far behind its front a sample is taken to be solid, as a share of the radius.
const THICKNESS: f32 = 0.5;
// The last share of the radius's square over which an occluder fades out.
const FALLOFF: f32 = 0.84;
// The most a radius spans, pixels: closer up it shrinks in metres instead, so a close-up stays cheap.
const MOST_RADIUS: f32 = 72.0;

// Where in view space the prepass's pixel at `uv` lies, `depth` metres before the eye.
fn view_position(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    return vec3<f32>(ndc.x * depth / post.ao.x, ndc.y * depth / post.ao.y, -depth);
}

// The first `n` of 32 bits.
fn first_bits(n: u32) -> u32 {
    return select((1u << (n & 31u)) - 1u, 0xffffffffu, n >= 32u);
}

// A slice of the hemisphere over the point `p` (view space), through the view vector `v`.
struct Slice {
    p: vec3<f32>,
    v: vec3<f32>,
    // The normal laid into it: its cosine to the view vector, and its sine towards the slice's own side.
    cos_n: f32,
    sin_n: f32,
    radius: f32,
};

// The bits of a slice that what the prepass holds at `pixel` shuts, `side` (1 or -1) of the view vector.
fn shut_by(s: Slice, pixel: vec2<i32>, size: vec2<i32>, side: f32) -> u32 {
    let inside = all(pixel >= vec2<i32>(0)) && all(pixel < size);
    let held = clamp(pixel, vec2<i32>(0), size - 1);
    let to = view_position((vec2<f32>(held) + 0.5) / vec2<f32>(size), textureLoad(tex_a, held, 0).w) - s.p;
    // Along the view vector (its front, its back) and aside of it.
    let toward = dot(to, s.v);
    let far2 = dot(to, to);
    let aside2 = max(far2 - toward * toward, 1e-12);
    let along = vec2<f32>(toward, toward - s.radius * THICKNESS);
    let shorten = inverseSqrt(aside2 + along * along);
    let c = along * shorten;
    let a = side * sqrt(aside2) * shorten;
    // From the normal: the sine's share of the slice, and past the horizon all of it on that side.
    let sine = a * s.cos_n - c * s.sin_n;
    let cosine = c * s.cos_n + a * s.sin_n;
    let share = 0.5 + 0.5 * select(sine, vec2<f32>(side), cosine <= vec2<f32>(0.0));
    let weight = select(0.0, saturate((1.0 - far2 / (s.radius * s.radius)) / FALLOFF), inside);
    let ends = vec2<u32>(round(32.0 * vec2<f32>(mix(share.y, share.x, weight), share.y)));
    return first_bits(ends.x) ^ first_bits(ends.y);
}

// What one slice through the point `p` sees (view space, normal `n`; `at` its place in the prepass's
// pixels, `size` of them), turned and its samples offset by `noise`. x: how much of it is open, y: its
// share of the hemisphere (1 over all of them), which the blur weighs it by.
fn slice_open(p: vec3<f32>, n: vec3<f32>, at: vec2<f32>, size: vec2<i32>, noise: vec2<f32>) -> vec2<f32> {
    let full_px = post.ao.z * post.ao.y * 0.5 * f32(size.y) / -p.z;
    let radius_px = min(full_px, MOST_RADIUS);
    if (radius_px < 1.0) {
        return vec2<f32>(1.0);
    }
    let v = -normalize(p);
    let way = vec2<f32>(cos(noise.x * 3.1415927), sin(noise.x * 3.1415927));
    // The slice's plane holds the view vector and this way across the picture (whose y is down).
    let across = vec3<f32>(way.x, -way.y, 0.0);
    let laid = vec2<f32>(max(dot(n, v), 0.0), dot(n, normalize(across - v * dot(across, v))));
    let share = max(length(laid), 1e-4);
    let s = Slice(p, v, laid.x / share, laid.y / share, post.ao.z * radius_px / full_px);
    var shut = 0u;
    for (var k = 0; k < STEPS; k = k + 1) {
        // Closer together near the point, and never on it.
        let t = (f32(k) + noise.y) / f32(STEPS);
        let out = way * (1.0 + t * sqrt(t) * (radius_px - 1.0));
        shut = shut | shut_by(s, vec2<i32>(floor(at + out)), size, 1.0) | shut_by(s, vec2<i32>(floor(at - out)), size, -1.0);
    }
    // Four bits at a time: how many are shut, and the sine from the view vector of the angle amid them.
    let twos = shut - ((shut >> 1u) & 0x55555555u);
    let fours = (twos & 0x33333333u) + ((twos >> 2u) & 0x33333333u);
    let sines = vec4<f32>(0.875, 0.625, 0.375, 0.125);
    let cosines = vec4<f32>(0.4841, 0.7806, 0.9270, 0.9922);
    let near = abs(s.sin_n * cosines - s.cos_n * sines);
    let far = abs(s.sin_n * cosines + s.cos_n * sines);
    let shut_near = vec4<f32>((vec4<u32>(fours) >> vec4<u32>(0u, 4u, 8u, 12u)) & vec4<u32>(15u));
    let shut_far = vec4<f32>((vec4<u32>(fours) >> vec4<u32>(28u, 24u, 20u, 16u)) & vec4<u32>(15u));
    let whole = dot(near + far, vec4<f32>(1.0));
    return vec2<f32>(1.0 - 0.25 * (dot(near, shut_near) + dot(far, shut_far)) / whole, share * whole * 0.25);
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

// r: how much of one slice of the hemisphere is open, g: view depth, b: how much of the sun a short march
// lets by, a: the slice's share of the hemisphere.
@fragment
fn fs_ssao(in: FullOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(tex_a));
    let pixel = vec2<i32>(in.clip.xy);
    let g = textureLoad(tex_a, pixel, 0);
    if (g.w > 900.0) {
        return vec4<f32>(1.0, g.w, 1.0, 1.0);
    }
    let n = normalize(g.xyz);
    // Sixteen turns in 4×4 pixels, and four offsets: every row and column of them has each (Jimenez 2016).
    let turn = f32((((pixel.x + pixel.y) & 3) << 2u) + (pixel.x & 3)) / 16.0;
    let offset = f32((pixel.y - pixel.x) & 3) * 0.25 + 0.125;
    let contact = contact_shadow(view_position(in.uv, g.w), n, g.w, size, turn);
    if (post.contact_fade.w < 0.5) {
        return vec4<f32>(1.0, g.w, contact, 1.0);
    }
    // A step of the depth's 11 bits nearer, so a flat surface does not shut its own sky.
    let open = slice_open(view_position(in.uv, g.w * 0.9992), n, in.clip.xy, size, vec2<f32>(turn, offset));
    return vec4<f32>(open.x, g.w, contact, open.y);
}

// The mean over the 4×4 pattern, of the pixels on this one's own surface: those near the plane through
// it (tex_b: the prepass). r: how much of the hemisphere is open, g: view depth, b: contact shadow.
@fragment
fn fs_ao_blur(in: FullOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(tex_a));
    let pixel = vec2<i32>(in.clip.xy);
    let depth = textureLoad(tex_a, pixel, 0).g;
    if (depth > 900.0) {
        return vec4<f32>(1.0, depth, 1.0, 1.0);
    }
    // How far along the normal a metre of depth goes at a pixel (its ray against the normal): here, and
    // the change from one pixel to the next.
    let n = normalize(textureLoad(tex_b, pixel, 0).xyz);
    let rise = dot(n, view_position(in.uv, 1.0));
    let across = vec2<f32>(n.x, -n.y) * 2.0 / (post.ao.xy * vec2<f32>(size));
    let near = 1.0 / (0.01 * depth + 0.01);
    var open = 0.0;
    var slices = 0.0;
    var lit = 0.0;
    var weight = 0.0;
    for (var y = -2; y <= 2; y = y + 1) {
        for (var x = -2; x <= 2; x = x + 1) {
            let at = pixel + vec2<i32>(x, y);
            let t = textureLoad(tex_a, clamp(at, vec2<i32>(0), size - 1), 0);
            let off = t.g * (rise + dot(across, vec2<f32>(f32(x), f32(y)))) - depth * rise;
            // Five wide with half its edges: four pixels wide, about its middle.
            let share = select(1.0, 0.5, abs(x) == 2) * select(1.0, 0.5, abs(y) == 2);
            let inside = all(at >= vec2<i32>(0)) && all(at < size);
            let w = select(0.0, share * max(0.0, 1.0 - abs(off) * near), inside);
            open = open + t.r * t.a * w;
            slices = slices + t.a * w;
            lit = lit + t.b * w;
            weight = weight + w;
        }
    }
    return vec4<f32>(open / slices, depth, lit / weight, 1.0);
}
