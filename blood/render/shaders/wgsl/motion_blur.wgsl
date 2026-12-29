// Motion blur (light/motion_blur.blood): the resolved picture smeared along the way each thing crossed it
// while the shutter was open. Three passes, after McGuire, Hennessy, Bukowski and Osman ("A
// Reconstruction Filter for Plausible Motion Blur"): the furthest any pixel of a tile moved, the
// furthest of the tiles round each, and a gather along that way, in which a sample counts as far
// as its own motion reaches here (in front) or this pixel's own does (behind). What stands still in
// front of what moves stays sharp, and what moves smears over its edges.

// temporal.wgsl's `Temporal`, as far as motion is read from it.
struct Temporal {
    reproject: mat4x4<f32>,
    jittered: mat4x4<f32>,
    view_proj: mat4x4<f32>,
    previous: mat4x4<f32>,
    render: vec4<f32>,
    output: vec4<f32>,
    jitter: vec4<f32>,
    depth: vec4<f32>,
};

struct Blur {
    // x: how long the shutter is open, in frames; y: the furthest anything smears, pixels; z: a
    // tile's side, pixels; w: what turns the samples from frame to frame.
    shutter: vec4<f32>,
};

// The resolved picture, its view depth in alpha; the models' own motion, at the scene's size; the
// tiles' motion.
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var motion: texture_2d<f32>;
@group(0) @binding(2) var tiles: texture_2d<f32>;
@group(0) @binding(3) var picture_sampler: sampler;
@group(0) @binding(4) var<uniform> t: Temporal;
@group(0) @binding(5) var<uniform> blur: Blur;

// What the motion target is cleared to (light/temporal.blood `NO_VELOCITY`): above it, nothing was drawn.
const NO_VELOCITY: f32 = 1000.0;
// Under this many pixels nothing smears.
const LEAST: f32 = 0.6;
const TAPS: i32 = 11;

struct FullOut {
    @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) index: u32) -> FullOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: FullOut;
    out.clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    return out;
}

// How far the thing shown at pixel `at` moved while the shutter was open, in pixels, at most
// `blur.shutter.y`; `depth`: its view depth.
fn smear(at: vec2<f32>, depth: f32) -> vec2<f32> {
    let uv = at * t.output.zw;
    var moved = vec2<f32>(0.0);
    var own = false;
    if (t.jitter.w > 0.5) {
        let size = vec2<i32>(t.render.xy);
        let v = textureLoad(motion, clamp(vec2<i32>(uv * t.render.xy), vec2<i32>(0), size - 1), 0).xy;
        if (v.x < NO_VELOCITY) {
            moved = -v;
            own = true;
        }
    }
    if (!own) {
        let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
        let was = t.reproject * vec4<f32>(ndc, t.depth.x / max(depth, 1.0e-4) - t.depth.y, 1.0);
        if (was.w > 1.0e-4) {
            moved = uv - ((was.xy / was.w) * vec2<f32>(0.5, -0.5) + 0.5);
        }
    }
    let pixels = moved * t.output.xy * blur.shutter.x;
    let far = length(pixels);
    return pixels * (min(far, blur.shutter.y) / max(far, 1.0e-4));
}

@fragment
fn fs_tiles(in: FullOut) -> @location(0) vec4<f32> {
    let side = i32(blur.shutter.z);
    let corner = vec2<i32>(in.clip.xy) * side;
    let last = vec2<i32>(t.output.xy) - 1;
    var most = vec2<f32>(0.0);
    var length2 = 0.0;
    for (var y = 1; y < side; y = y + 3) {
        for (var x = 1; x < side; x = x + 3) {
            let at = min(corner + vec2<i32>(x, y), last);
            let m = smear(vec2<f32>(at) + 0.5, textureLoad(picture, at, 0).a);
            let l = dot(m, m);
            if (l > length2) {
                length2 = l;
                most = m;
            }
        }
    }
    return vec4<f32>(most, 0.0, 0.0);
}

@fragment
fn fs_neighbours(in: FullOut) -> @location(0) vec4<f32> {
    let here = vec2<i32>(in.clip.xy);
    let last = vec2<i32>(textureDimensions(tiles)) - 1;
    var most = vec2<f32>(0.0);
    var length2 = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let m = textureLoad(tiles, clamp(here + vec2<i32>(x, y), vec2<i32>(0), last), 0).xy;
            let l = dot(m, m);
            // A corner tile's motion counts only where it points here.
            let points = x == 0 || y == 0 || dot(m, vec2<f32>(f32(-x), f32(-y))) != 0.0;
            if (l > length2 && points) {
                length2 = l;
                most = m;
            }
        }
    }
    return vec4<f32>(most, 0.0, 0.0);
}

fn light_of(stored: vec3<f32>) -> vec3<f32> {
    let e = clamp(stored, vec3<f32>(0.0), vec3<f32>(0.9995));
    return e / (1.0 - max(e.r, max(e.g, e.b)));
}

@fragment
fn fs_blur(in: FullOut) -> @location(0) vec4<f32> {
    let at = vec2<i32>(in.clip.xy);
    let own = textureLoad(picture, at, 0);
    let noise = fract(52.9829189 * fract(dot(floor(in.clip.xy) + blur.shutter.w * vec2<f32>(47.0, 17.0), vec2<f32>(0.06711056, 0.00583715))));
    // The tile's motion, its edges broken up so no tile shows.
    let tile_size = vec2<i32>(textureDimensions(tiles));
    let tile = vec2<i32>(floor(in.clip.xy / blur.shutter.z + (noise - 0.5) * 0.5));
    let way = textureLoad(tiles, clamp(tile, vec2<i32>(0), tile_size - 1), 0).xy;
    let span = length(way);
    if (span < LEAST) {
        return own;
    }
    let mine = length(smear(in.clip.xy, own.a));
    var weight = 1.0 / max(mine, 1.0);
    var sum = light_of(own.rgb) * weight;
    for (var i = 0; i < TAPS; i = i + 1) {
        if (i == TAPS / 2) {
            continue;
        }
        let share = (f32(i) + noise) / f32(TAPS) - 0.5;
        let point = in.clip.xy + way * share;
        let q = clamp(vec2<i32>(point), vec2<i32>(0), vec2<i32>(t.output.xy) - 1);
        let c = textureLoad(picture, q, 0);
        let far = abs(share) * span;
        let its = length(smear(vec2<f32>(q) + 0.5, c.a));
        // How far in front of this pixel the sample is, or behind it, softly.
        let soft = 0.02 * own.a + 0.05;
        let front = saturate(1.0 - (c.a - own.a) / soft);
        let behind = saturate(1.0 - (own.a - c.a) / soft);
        let cone = saturate(1.0 - far / max(its, 1.0e-3));
        let cone_here = saturate(1.0 - far / max(mine, 1.0e-3));
        let both = (1.0 - smoothstep(0.95 * its, 1.05 * its + 1.0e-3, far)) * (1.0 - smoothstep(0.95 * mine, 1.05 * mine + 1.0e-3, far));
        let w = (front * cone + behind * cone_here + both * 2.0) / max(its, 1.0);
        sum = sum + light_of(c.rgb) * w;
        weight = weight + w;
    }
    let light = sum / weight;
    return vec4<f32>(light / (1.0 + max(light.r, max(light.g, light.b))), own.a);
}
