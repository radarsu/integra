// Temporal anti-aliasing and upscaling (light/temporal.blood, `Settings.temporal`): each output pixel takes
// this frame's jittered samples round it and the history where its point was a frame before,
// clipped to what this frame shows there, and writes the blend as the next frame's history: the
// scene's stored light (compressed already, `encode_hdr`) in rgb, the view depth it was at in alpha;
// and beside it the lock, where a line thinner than a scene pixel was seen.

struct Temporal {
    // This frame's unjittered NDC and depth to the frame before's clip space.
    reproject: mat4x4<f32>,
    // This frame's view-projection, jittered and unjittered; the frame before's (velocity.wgsl).
    jittered: mat4x4<f32>,
    view_proj: mat4x4<f32>,
    previous: mat4x4<f32>,
    // The scene's size and its inverse.
    render: vec4<f32>,
    // The output's size and its inverse.
    output: vec4<f32>,
    // xy: the jitter (pixels, as the projection moved the scene), z: 1 where the history is taken,
    // w: 1 where models' motion was drawn.
    jitter: vec4<f32>,
    // x, y: a depth d's view depth is x / (d + y); z: the samples' expected weight a pixel; w: the
    // most lightning lights anything by against the frame before (below 1, the least; 1: it has not
    // changed).
    depth: vec4<f32>,
};

@group(0) @binding(0) var scene_light: texture_2d<f32>;
@group(0) @binding(1) var scene_depth: texture_depth_2d;
@group(0) @binding(2) var motion: texture_2d<f32>;
@group(0) @binding(3) var opaque_light: texture_2d<f32>;
@group(0) @binding(4) var history: texture_2d<f32>;
@group(0) @binding(5) var history_sampler: sampler;
@group(0) @binding(6) var<uniform> t: Temporal;
// The frame before's lock (`pack_lock`): the frames it has left, the line's light and its view
// depth when last seen, and whether the history there holds light that writes no depth.
@group(0) @binding(7) var lock_history: texture_2d<u32>;

// A sample d output pixels off weighs exp(-KERNEL d²) (light/temporal.blood `RESOLVE_KERNEL`): a
// Gaussian about as wide as the pixel, so the frames add up to the pixel's own area.
const KERNEL: f32 = 4.5;
// Where no history is taken, and for light that writes no depth, a sample d scene pixels off
// weighs exp(-FRESH_KERNEL d²): Blackman-Harris's shape, wide enough that no output pixel falls
// between the samples.
const FRESH_KERNEL: f32 = 2.29;
// What the motion target is cleared to (light/temporal.blood `NO_VELOCITY`): above it, nothing was drawn.
const NO_VELOCITY: f32 = 1000.0;
// The share of the blend this frame's light has where the history holds still, and the most it
// has where the samples land nearest the pixel.
const LEAST_NEW: f32 = 0.06;
const MOST_NEW: f32 = 0.5;
// The share it has instead from this many output pixels of motion a frame. A history that moves is
// read between its pixels every frame, and each reading takes a little of the finest detail: at the
// share of one that holds still a pixel is read some sixteen times over, and gravel and grass
// smear as soon as the camera walks.
const MOVING_NEW: f32 = 0.25;
const MOVING_READ: f32 = 1.0;
// How wide the clipping box is, in standard deviations of the light round the pixel: wider where
// the history holds still, narrower where the picture moves (less of a trail).
const BOX_STILL: f32 = 1.25;
const BOX_MOVING: f32 = 0.85;
// Output pixels of motion a frame over which the box narrows.
const MOVING_PIXELS: f32 = 6.0;
// How much nearer than the point (a share of its depth) what the history saw there must have been
// for it to have hidden the point: a disocclusion.
const DISOCCLUDED: f32 = 0.06;
// How strongly a difference from the opaque scene makes a pixel reactive (its light the light
// that writes no depth), per unit of stored light.
const REACTIVE_GAIN: f32 = 24.0;
// Above this a reactive pixel's history holds its light that writes no depth: the next frame
// starts that pixel afresh.
const REACTIVE_KEPT: f32 = 0.25;
// A scene pixel is a thin line (thinner than a pixel, caught only by some of the samples' places)
// where it is lighter or darker than both its neighbours across, by this share of the lightest.
const LOCK_CONTRAST: f32 = 0.15;
// Frames a lock lasts after its line was last seen (held fully for the first half).
const LOCK_FRAMES: u32 = 16u;
// Output pixels of motion a frame from which a lock holds less, and at which it stops holding.
const LOCK_STEADY: f32 = 2.0;
const LOCK_MOVING: f32 = 8.0;
// How far (a share of the lighter) the history may lie outside the line's light and the clipped
// light round it and still be the line's.
const LOCK_MARGIN: f32 = 0.1;
// How near (a share of it) the history's depth must be to the line's, or to the surface's now,
// for the history to be the line's: what passed in front of it is not held.
const LOCK_DEPTH: f32 = 0.02;
// Output pixels apart, a frame before, of the line at its own depth and the surface now, from
// which a line held at its depth holds nothing: the camera stepping past a line nearer or farther
// than what is behind it moves the two apart, and holding it would draw it where it was.
const LOCK_APART: f32 = 1.0;
// Where lightning changed, how wide the history is averaged round the pixel to say how the light there
// was (`fs_resolve`): the samples' spline is 1/4 of a scene pixel squared wide, the history's own
// pixels and the bilinear taps 0.28 of an output pixel's, and the taps, half of them r across and
// down, r²/2 more. Half stay on the pixel, so no detail is ever read by its opposite.
const SPLINE_WIDTH: f32 = 0.25;
const TAP_WIDTH: f32 = 0.28;

struct FullOut {
    @builtin(position) clip: vec4<f32>,
};

struct Resolved {
    @location(0) history: vec4<f32>,
    @location(1) lock: vec4<u32>,
};

// A lock in 32 bits: the frames it has left (5 bits), the line's light (8 bits), whether the
// pixel was reactive (1 bit) and the line's view depth's logarithm (18 bits, from 2⁻⁸ to 2¹⁶
// metres).
fn pack_lock(left: u32, light: f32, depth: f32, reactive: bool) -> vec4<u32> {
    let l = u32(round(saturate(light) * 255.0));
    let d = u32(round(saturate((log2(max(depth, 1.0e-6)) + 8.0) / 24.0) * 262143.0));
    return vec4<u32>(min(left, 31u) | (l << 5u) | (select(0u, 1u, reactive) << 13u) | (d << 14u), 0u, 0u, 0u);
}

struct Lock {
    left: u32,
    light: f32,
    depth: f32,
};

fn unpack_lock(v: u32) -> Lock {
    return Lock(v & 31u, f32((v >> 5u) & 255u) / 255.0, exp2(f32(v >> 14u) / 262143.0 * 24.0 - 8.0));
}

fn was_reactive(v: u32) -> bool {
    return (v & (1u << 13u)) != 0u;
}

@vertex
fn vs_resolve(@builtin(vertex_index) index: u32) -> FullOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: FullOut;
    out.clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    return out;
}

fn to_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        0.25 * c.r + 0.5 * c.g + 0.25 * c.b,
        0.5 * c.r - 0.5 * c.b,
        -0.25 * c.r + 0.5 * c.g - 0.25 * c.b,
    );
}

fn from_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

// The history at `uv` through a Catmull-Rom filter in five bilinear taps (the corners' weights are
// small and left out), so what is carried frame after frame keeps its edges.
fn history_at(uv: vec2<f32>) -> vec3<f32> {
    let size = t.output.xy;
    let p = uv * size;
    let centre = floor(p - 0.5) + 0.5;
    let f = p - centre;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let at12 = (centre + w2 / w12) * t.output.zw;
    let at0 = (centre - 1.0) * t.output.zw;
    let at3 = (centre + 2.0) * t.output.zw;
    let a = textureSampleLevel(history, history_sampler, vec2<f32>(at12.x, at0.y), 0.0).rgb * (w12.x * w0.y);
    let b = textureSampleLevel(history, history_sampler, vec2<f32>(at0.x, at12.y), 0.0).rgb * (w0.x * w12.y);
    let c = textureSampleLevel(history, history_sampler, at12, 0.0).rgb * (w12.x * w12.y);
    let d = textureSampleLevel(history, history_sampler, vec2<f32>(at3.x, at12.y), 0.0).rgb * (w3.x * w12.y);
    let e = textureSampleLevel(history, history_sampler, vec2<f32>(at12.x, at3.y), 0.0).rgb * (w12.x * w3.y);
    let weight = w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    return max((a + b + c + d + e) / weight, vec3<f32>(0.0));
}

// A scene pixel's weight `d` scene pixels off: the quadratic B-spline, whose weights over a 3x3 add
// up to 1 wherever the pixel lies in it and fade out at its edge, so nothing jumps with the jitter.
fn spline(d: vec2<f32>) -> f32 {
    let a = abs(d);
    let far = max(1.5 - a, vec2<f32>(0.0));
    let w = select(0.5 * far * far, 0.75 - a * a, a < vec2<f32>(0.5));
    return w.x * w.y;
}

// `h` brought towards `mean` until it is inside the box `mean ± extent` (in YCoCg).
fn clip_to_box(h: vec3<f32>, mean: vec3<f32>, extent: vec3<f32>) -> vec3<f32> {
    let off = h - mean;
    let reach = abs(off) / max(extent, vec3<f32>(1.0e-5));
    let most = max(reach.x, max(reach.y, reach.z));
    return select(h, mean + off / most, most > 1.0);
}

fn view_depth(d: f32) -> f32 {
    return t.depth.x / (d + t.depth.y);
}

// Whether the middle of three scene pixels in a row is a line: lighter or darker than both.
fn ridge(a: f32, middle: f32, b: f32) -> bool {
    let least = min(abs(middle - a), abs(middle - b));
    return (middle - a) * (middle - b) > 0.0 && least > LOCK_CONTRAST * max(middle, max(a, b));
}

@fragment
fn fs_resolve(in: FullOut) -> Resolved {
    let uv = in.clip.xy * t.output.zw;
    let size = vec2<i32>(t.render.xy);
    // This pixel's centre in the scene's pixels, and where each scene pixel's sample shows the
    // unjittered picture: the jitter moved the scene the other way (and y is down on the picture,
    // up in NDC), so its centre plus the jitter across and less it down.
    let q = uv * t.render.xy;
    let shift = vec2<f32>(t.jitter.x, -t.jitter.y);
    let nearest = vec2<i32>(floor(q - shift));
    // Output pixels per scene pixel: distances are taken in output pixels, so the samples nearest
    // the pixel's centre weigh most.
    let ratio = t.output.y * t.render.w;
    let history_on = t.jitter.z > 0.5;

    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    var fresh_sum = vec3<f32>(0.0);
    var fresh_weight = 0.0;
    let relights = t.depth.w != 1.0;
    var round_sum = vec3<f32>(0.0);
    var round_weight = 0.0;
    var m1 = vec3<f32>(0.0);
    var m2 = vec3<f32>(0.0);
    var lo = vec3<f32>(1.0e9);
    var hi = vec3<f32>(-1.0e9);
    // The nearest surface round the pixel (reversed depth: the largest), and where.
    var front = -1.0;
    var front_at = nearest;
    var lumas: array<f32, 9>;
    var middle = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let p = clamp(nearest + vec2<i32>(x, y), vec2<i32>(0), size - 1);
            let c = textureLoad(scene_light, p, 0).rgb;
            lumas[(y + 1) * 3 + x + 1] = luma(c);
            let d = vec2<f32>(p) + 0.5 + shift - q;
            let w = exp(-KERNEL * dot(d, d) * ratio * ratio);
            sum = sum + c * w;
            weight = weight + w;
            let f = exp(-FRESH_KERNEL * dot(d, d));
            fresh_sum = fresh_sum + c * f;
            fresh_weight = fresh_weight + f;
            if (relights) {
                let r = spline(d);
                round_sum = round_sum + c * r;
                round_weight = round_weight + r;
            }
            let o = to_ycocg(c);
            m1 = m1 + o;
            m2 = m2 + o * o;
            lo = min(lo, o);
            hi = max(hi, o);
            let z = textureLoad(scene_depth, p, 0);
            if (x == 0 && y == 0) {
                middle = z;
            }
            if (z > front) {
                front = z;
                front_at = p;
            }
        }
    }
    let current = sum / max(weight, 1.0e-6);
    let fresh = fresh_sum / max(fresh_weight, 1.0e-6);
    let depth_now = view_depth(front);
    // A thin line at the nearest scene pixel, across or down: locked afresh, its light and depth
    // kept.
    var thin = ridge(lumas[3], lumas[4], lumas[5]) || ridge(lumas[1], lumas[4], lumas[7]);

    // Reactive: where the light that writes no depth changed the pixel, this frame's alone.
    let opaque = textureLoad(opaque_light, clamp(nearest, vec2<i32>(0), size - 1), 0).rgb;
    let here = textureLoad(scene_light, clamp(nearest, vec2<i32>(0), size - 1), 0).rgb;
    let changed = abs(here - opaque);
    let reactive = saturate(max(changed.r, max(changed.g, changed.b)) * REACTIVE_GAIN);
    // Where it is, the history written holds that light: the next frame takes none of it.
    let flagged = reactive > REACTIVE_KEPT;
    var seen_lock = pack_lock(select(0u, LOCK_FRAMES, thin), lumas[4], view_depth(middle), flagged);

    if (!history_on) {
        return Resolved(vec4<f32>(fresh, depth_now), seen_lock);
    }

    // Where the nearest surface round the pixel was a frame before: its own motion where it drew
    // one, else the camera's move.
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    var before = uv;
    var depth_before = depth_now;
    var drawn = false;
    if (t.jitter.w > 0.5) {
        let v = textureLoad(motion, front_at, 0).xy;
        if (v.x < NO_VELOCITY) {
            before = uv + v;
            drawn = true;
        }
    }
    // What moves by itself takes no lock: it would hold where the model was.
    if (drawn) {
        thin = false;
        seen_lock = pack_lock(0u, 0.0, 1.0, flagged);
    }
    if (!drawn) {
        let was = t.reproject * vec4<f32>(ndc, front, 1.0);
        before = (was.xy / was.w) * vec2<f32>(0.5, -0.5) + 0.5;
        depth_before = was.w;
    }
    let inside = all(before >= vec2<f32>(0.0)) && all(before <= vec2<f32>(1.0));
    // What the history saw there: if all of it was nearer than this point, the point was hidden.
    let seen = textureGather(3, history, history_sampler, before);
    let farthest = max(max(seen.x, seen.y), max(seen.z, seen.w));
    let hidden = depth_before > farthest * (1.0 + DISOCCLUDED) + 0.05;
    // The locks of the four pixels the history is fetched between: the strongest, and whether any
    // held light that writes no depth (a ring or a spark that has moved on: none of it is taken).
    let last = vec2<i32>(t.output.xy) - 1;
    let corner = vec2<i32>(floor(before * t.output.xy - 0.5));
    var texel = clamp(corner, vec2<i32>(0), last);
    var strongest = textureLoad(lock_history, texel, 0).r;
    var lit = was_reactive(strongest);
    for (var k = 1; k < 4; k = k + 1) {
        let at = clamp(corner + vec2<i32>(k & 1, k >> 1u), vec2<i32>(0), last);
        let other = textureLoad(lock_history, at, 0).r;
        lit = lit || was_reactive(other);
        if ((other & 31u) > (strongest & 31u)) {
            strongest = other;
            texel = at;
        }
    }
    if (!inside || hidden || lit) {
        // Nothing to take: this frame's samples, a scene pixel wide.
        return Resolved(vec4<f32>(fresh, depth_now), seen_lock);
    }

    // The history, clipped to the light round the pixel now (its spread, within its range).
    let moved = length((before - uv) * t.output.xy);
    let gamma = mix(BOX_STILL, BOX_MOVING, saturate(moved / MOVING_PIXELS));
    let mean = m1 / 9.0;
    let spread = sqrt(max(m2 / 9.0 - mean * mean, vec3<f32>(0.0)));
    let box_lo = max(mean - gamma * spread, lo);
    let box_hi = min(mean + gamma * spread, hi);
    // Lightning lights the whole picture for a frame or two: where it changed, the history is lit as
    // the picture is now, by how the light round the pixel changed. Left as it was, a flash would
    // stay on the thin lines a lock holds and along every edge (whose box reaches to the brighter
    // side of it) for frames after it is over. The samples round a pixel differ from frame to frame
    // by more than a faint flicker lights them, so it is never relit by more than that can have.
    var relit = vec3<f32>(1.0);
    if (relights) {
        let scale = t.render.y * t.output.w;
        let reach = sqrt(2.0 * max(SPLINE_WIDTH - TAP_WIDTH * scale * scale, 0.0)) * t.render.zw;
        var lit_before = 0.5 * textureSampleLevel(history, history_sampler, before, 0.0).rgb;
        for (var k = 0; k < 4; k = k + 1) {
            let off = vec2<f32>(f32(k & 1) * 2.0 - 1.0, f32(k >> 1u) * 2.0 - 1.0);
            lit_before = lit_before + 0.125 * textureSampleLevel(history, history_sampler, before + off * reach, 0.0).rgb;
        }
        let change = round_sum / round_weight / max(lit_before, vec3<f32>(1.0e-3));
        relit = clamp(change, vec3<f32>(min(t.depth.w, 1.0)), vec3<f32>(max(t.depth.w, 1.0)));
    }
    let taken = history_at(before) * relit;
    let clipped = from_ycocg(clip_to_box(to_ycocg(taken), (box_lo + box_hi) * 0.5, (box_hi - box_lo) * 0.5));
    // A thin line the samples miss this frame is not in the box: where one was seen lately, the
    // history is held unclipped while it is the line's: between the line's light and the light
    // round it (a shadow or a light change brings light outside both, and is clipped), and at
    // the surface's depth now, or at the line's where the camera's move takes the line where it
    // takes the surface (not what passed in front, nor a line the camera steps past). It holds less the more
    // the picture moves, and not where the pixel is reactive or a model moves. The lock is the
    // strongest of the four pixels the history was fetched between, as a moving line spreads
    // over two.
    var was = unpack_lock(strongest);
    was.light = saturate(was.light * luma(relit));
    let taken_depth = textureLoad(history, texel, 0).a;
    let lt = luma(taken);
    let lb = luma(clipped);
    let margin = LOCK_MARGIN * max(lb, was.light);
    let between = lt >= min(lb, was.light) - margin && lt <= max(lb, was.light) + margin;
    let near_line = abs(taken_depth - was.depth) <= LOCK_DEPTH * was.depth;
    let near_now = abs(taken_depth - depth_now) <= LOCK_DEPTH * depth_now;
    let at_line = t.reproject * vec4<f32>(ndc, t.depth.x / max(was.depth, 1.0e-6) - t.depth.y, 1.0);
    let apart = length(((at_line.xy / at_line.w) * vec2<f32>(0.5, -0.5) + 0.5 - before) * t.output.xy);
    let along = select(0.0, 1.0 - smoothstep(0.0, LOCK_APART, apart), near_line);
    let still = 1.0 - smoothstep(LOCK_STEADY, LOCK_MOVING, moved);
    let strength = saturate(f32(was.left) / f32(LOCK_FRAMES / 2u)) * still * (1.0 - reactive);
    let hold = select(0.0, strength * select(along, 1.0, near_now), between && !drawn);
    let carried = mix(clipped, taken, hold);
    let left = select(max(was.left, 1u) - 1u, 0u, flagged || drawn);
    let lock = select(pack_lock(left, was.light, was.depth, flagged), seen_lock, thin);

    // This frame's share: more where its samples land near the pixel's centre (their weight over
    // what a pixel takes on average), all of it where the pixel is reactive.
    let confidence = weight / max(t.depth.z, 1.0e-3);
    let moving = smoothstep(0.0, MOVING_READ, moved);
    let least = mix(LEAST_NEW, MOVING_NEW, moving);
    var share = clamp(least * confidence, least * 0.2, MOST_NEW);
    // Anti-flicker: where the history holds still, light that differs from it only a little goes in
    // more slowly, so a highlight a sample catches one frame in several does not pulse.
    let lc = luma(current);
    let lh = luma(carried);
    let steady = 1.0 - abs(lc - lh) / max(max(lc, lh), 0.2);
    share = share * mix(1.0, 0.6, steady * steady * (1.0 - moving));
    // Reactive, this frame's light alone, a scene pixel wide (the sprites drawn at its scale).
    share = mix(share, 1.0, reactive);
    return Resolved(vec4<f32>(mix(carried, mix(current, fresh, reactive), share), depth_now), lock);
}
