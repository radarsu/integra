// Emitters expanded on the GPU (effects/vfx_emit_gpu.blood): each workgroup takes a chunk of one emitter's
// candidates (all of them, or every so many where it has more than a chunk holds), works each out as
// `VfxEmitter.particle` does on the CPU (line for line: that is the reference a test holds this to),
// sorts the chunk back to front (a bitonic sort in the workgroup) and writes its sprites
// (data/vfx.blood `VfxSprite`, five vec4s each) from the chunk's base. Candidates that draw nothing are
// written as nothing (no size, no alpha) at the chunk's back. The hash, the directions and the curl
// noise's waves come first, from vfx_sample.wgsl.

struct Emitter {
    origin: vec3<f32>,
    age: f32,
    velocity: vec3<f32>,
    still: f32,
    right: vec3<f32>,
    scale: f32,
    up: vec3<f32>,
    intensity: f32,
    forward: vec3<f32>,
    keep: f32,
    start: f32,
    rate: f32,
    newest: u32,
    rates: u32,
    bursts: u32,
    drawn: u32,
    seed: u32,
    flags: u32,
    life: vec2<f32>,
    speed: vec2<f32>,
    radius: f32,
    angle: f32,
    length: f32,
    spread: f32,
    direction: vec3<f32>,
    inherit: f32,
    gravity: vec3<f32>,
    drag: f32,
    attract: f32,
    orbit: f32,
    turbulence: vec2<f32>,
    size_random: vec2<f32>,
    spin: vec2<f32>,
    spin_rate: vec2<f32>,
    stretch: f32,
    lit: f32,
    color: vec3<f32>,
    soft: f32,
    color_end: vec3<f32>,
    book: u32,
    ramp: f32,
    fps: f32,
    frame_span: f32,
    curves: u32,
    path: u32,
    path_span: f32,
    curl: vec2<f32>,
    curl_evolve: f32,
    frame_from: f32,
    pad0: u32,
    pad1: u32,
}

struct Chunk {
    emitter: u32,
    first: u32,
    count: u32,
    base: u32,
}

struct Params {
    eye: vec4<f32>,
    forward: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> emitters: array<Emitter>;
@group(0) @binding(2) var<storage, read> rows: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> chunks: array<Chunk>;
@group(0) @binding(4) var<storage, read_write> sprites: array<vec4<f32>>;

// Candidates a workgroup expands (effects/vfx_emit_gpu.blood `CHUNK`), samples in a row (`ROW`).
const EMIT_CHUNK: u32 = 1024u;
const EMIT_ROW: u32 = 32u;
const EMIT_NO_PATH: u32 = 0xffffffffu;
const EMIT_SPHERE: u32 = 1u;
const EMIT_DISC: u32 = 2u;
const EMIT_RING: u32 = 3u;
const EMIT_CONE: u32 = 4u;
const EMIT_LINE: u32 = 5u;
const EMIT_RANDOM: u32 = 0x8u;
const EMIT_FRAME: u32 = 0x10u;
const EMIT_SURFACE: u32 = 0x20u;
const EMIT_ATTACHED: u32 = 0x40u;
const EMIT_FLAT: u32 = 0x80u;
// data/vfx.blood `BOOK_FLAT`.
const EMIT_SPRITE_FLAT: u32 = 0x10000u;
// Sort keys: a padding slot (past the chunk's count) and a candidate drawing nothing, both drawn
// before (behind) every sprite, the padding first so it falls outside the chunk's slots.
const EMIT_PADDING: f32 = 3.4e38;
const EMIT_NOTHING: f32 = 3.0e38;

var<workgroup> keys: array<f32, EMIT_CHUNK>;
var<workgroup> order: array<u32, EMIT_CHUNK>;
var<workgroup> place: array<u32, EMIT_CHUNK>;

fn row_at(row: u32, x: f32) -> vec4<f32> {
    let at = clamp(x, 0.0, 1.0) * f32(EMIT_ROW - 1u);
    let i = min(u32(floor(at)), EMIT_ROW - 2u);
    let f = at - f32(i);
    let a = rows[row * EMIT_ROW + i];
    let b = rows[row * EMIT_ROW + i + 1u];
    return a + (b - a) * f;
}

fn turned(p: vec3<f32>, pivot: vec3<f32>, axis: vec3<f32>, angle: f32) -> vec3<f32> {
    let v = p - pivot;
    let s = sin(angle);
    let c = cos(angle);
    return pivot + v * c + cross(axis, v) * s + axis * (dot(axis, v) * (1.0 - c));
}

// data/sample.blood `curl_swept`: the curl at `p` summed over the time from `t` to `t + span`.
fn curl_swept(p: vec3<f32>, t: f32, span: f32) -> vec3<f32> {
    let mid = t + 0.5 * span;
    // Each octave's cosine summed over the span, once for its three waves.
    var summed: array<f32, 3>;
    for (var o = 0u; o < 3u; o++) {
        let m = CURL_OCTAVES[o].x;
        summed[o] = 2.0 * sin(0.5 * m * span) / m;
    }
    var d: array<vec3<f32>, 3>;
    for (var c = 0u; c < 3u; c++) {
        var acc = vec3<f32>(0.0);
        for (var o = 0u; o < 3u; o++) {
            let w = CURL_WAVES[c * 3u + o];
            let octave = CURL_OCTAVES[o];
            let k = octave.x * TAU;
            let arg = k * dot(w.xyz, p) + w.w + mid * octave.x;
            acc += w.xyz * (cos(arg) * k * octave.y * summed[o]);
        }
        d[c] = acc;
    }
    let n = 1.0 / (TAU * 1.2);
    return vec3<f32>(d[2].y - d[1].z, d[0].z - d[2].x, d[1].x - d[0].y) * n;
}

// data/sample.blood `curled` and `curl_turn`: born at `at`, the eddy it was born in ridden as it turns.
fn curled(at: vec3<f32>, c: vec2<f32>, evolve: f32, born: f32, a: f32) -> vec3<f32> {
    let size = max(c.y, 1e-4);
    let turn = (evolve + c.x / size) * TAU;
    return curl_swept(at / size, born * evolve * TAU, turn * a) * (c.x / turn);
}

fn pick(r: vec2<f32>, k: f32) -> f32 {
    return r.x + (r.y - r.x) * k;
}

struct Made {
    live: bool,
    // data/vfx.blood `VfxSprite`, five vec4s.
    a: vec4<f32>,
    b: vec4<f32>,
    c: vec4<f32>,
    d: vec4<f32>,
    e: vec4<f32>,
}

fn nothing() -> Made {
    let zero = vec4<f32>(0.0);
    return Made(false, zero, zero, zero, zero, zero);
}

// data/emit.blood `VfxEmitter.particle`.
fn particle(e: Emitter, j: u32) -> Made {
    if (j >= e.drawn || j >= e.rates + e.bursts) {
        return nothing();
    }
    var id: u32;
    var born: f32;
    if (j < e.rates) {
        let k = e.newest - j;
        id = 1000000u + k;
        born = e.start + (f32(k) + emit_hash(e.seed, 7u, k)) / e.rate;
    } else {
        id = e.bursts - 1u - (j - e.rates);
        born = e.start;
    }
    if (born > e.age) {
        return nothing();
    }
    let life = pick(e.life, emit_hash(e.seed, 1u, id));
    let a = e.age - born;
    if (a > life || (e.keep < 1.0 && emit_hash(e.seed, 2u, id) >= e.keep)) {
        return nothing();
    }
    let u = clamp(a / life, 0.0, 1.0);
    var origin = e.origin;
    if ((e.flags & EMIT_ATTACHED) == 0u) {
        if (e.path == EMIT_NO_PATH) {
            origin = e.origin - e.velocity * max(a - e.still, 0.0);
        } else {
            let p = row_at(e.path, a / max(e.path_span, 1e-6));
            if (p.w <= 0.999) {
                return nothing();
            }
            origin = p.xyz;
        }
    }
    let s = e.scale;
    let r = e.radius;
    let surface = (e.flags & EMIT_SURFACE) != 0u;
    let shape = e.flags & 7u;
    let h3 = emit_hash(e.seed, 3u, id);
    let h4 = emit_hash(e.seed, 4u, id);
    let h5 = emit_hash(e.seed, 5u, id);
    var spot = vec3<f32>(0.0);
    var outward = sphere(h3, h4);
    if (shape == EMIT_SPHERE) {
        let cube_root = select(0.0, pow(h5, 1.0 / 3.0), h5 > 0.0);
        spot = outward * select(r * cube_root, r, surface);
    } else if (shape == EMIT_DISC || shape == EMIT_RING) {
        let angle = h3 * TAU;
        outward = e.right * cos(angle) + e.forward * sin(angle);
        spot = outward * select(r * sqrt(h5), r, surface || shape == EMIT_RING);
    } else if (shape == EMIT_CONE) {
        outward = stray(e.forward, e.angle, h3, h4);
    } else if (shape == EMIT_LINE) {
        spot = e.forward * (e.length * h3);
        outward = sphere(h4, h5);
    }
    var direction = outward;
    if ((e.flags & 0x18u) == EMIT_RANDOM) {
        direction = sphere(emit_hash(e.seed, 6u, id), emit_hash(e.seed, 7u, id));
    } else if ((e.flags & 0x18u) == EMIT_FRAME) {
        direction = e.direction;
    }
    direction = stray(direction, e.spread, emit_hash(e.seed, 8u, id), emit_hash(e.seed, 9u, id));
    let v0 = direction * (pick(e.speed, emit_hash(e.seed, 10u, id)) * s) + e.velocity * e.inherit;
    let g = e.gravity;
    var offset: vec3<f32>;
    var velocity: vec3<f32>;
    if (e.drag > 1e-4) {
        let k = e.drag;
        let decay = exp(-k * a);
        let terminal = g * (1.0 / k);
        offset = terminal * a + (v0 - terminal) * ((1.0 - decay) / k);
        velocity = terminal + (v0 - terminal) * decay;
    } else {
        offset = v0 * a + g * (0.5 * a * a);
        velocity = v0 + g * a;
    }
    var p = origin + spot + offset;
    if (e.attract > 0.0) {
        p = origin + (p - origin) * exp(-e.attract * a);
    }
    if (e.orbit != 0.0) {
        p = turned(p, origin, e.up, e.orbit * a);
    }
    if (e.turbulence.x > 0.0) {
        let w = max(e.turbulence.y, 0.01) * a * TAU;
        let wobble = vec3<f32>(
            sin(w + emit_hash(e.seed, 11u, id) * 6.283) + 0.5 * sin(w * 2.3 + emit_hash(e.seed, 12u, id) * 6.283),
            sin(w * 0.9 + emit_hash(e.seed, 13u, id) * 6.283) + 0.5 * sin(w * 1.7 + emit_hash(e.seed, 14u, id) * 6.283),
            sin(w * 1.1 + emit_hash(e.seed, 15u, id) * 6.283) + 0.5 * sin(w * 2.1 + emit_hash(e.seed, 16u, id) * 6.283),
        );
        p = p + wobble * (e.turbulence.x * s * 0.67 * sqrt(u));
    }
    if (e.curl.x > 0.0) {
        p = p + curled(origin + spot, e.curl, e.curl_evolve, born, a);
    }
    let curves = row_at(e.curves, u);
    let size = curves.x * pick(e.size_random, emit_hash(e.seed, 17u, id)) * s;
    var alpha = clamp(curves.y * e.intensity, 0.0, 1.0);
    if (size <= 0.0 || alpha <= 0.0) {
        return nothing();
    }
    let color = mix(e.color, e.color_end, u);
    let spin = pick(e.spin, emit_hash(e.seed, 18u, id)) + pick(e.spin_rate, emit_hash(e.seed, 19u, id)) * a;
    let glow = curves.z * e.intensity;
    if (e.keep < 1.0) {
        alpha = 1.0 - pow(1.0 - alpha, 1.0 / e.keep);
    }
    var frame = e.frame_from + u * e.frame_span;
    if (e.fps >= 0.0) {
        frame = e.frame_from + emit_hash(e.seed, 21u, id) * e.frame_span + a * e.fps;
    }
    let soft = select(min(size, 1.5) * 0.6, e.soft, e.soft >= 0.0);
    var axis = vec3<f32>(0.0);
    var book = e.book;
    if ((e.flags & EMIT_FLAT) != 0u) {
        axis = vec3<f32>(0.0, 1.0, 0.0);
        book = book | EMIT_SPRITE_FLAT;
    } else if (e.stretch > 0.0) {
        axis = velocity * e.stretch;
    }
    let seed = 0.001 + 0.998 * emit_hash(e.seed, 20u, id);
    return Made(
        true,
        vec4<f32>(p, size),
        vec4<f32>(color, alpha),
        vec4<f32>(axis, spin),
        vec4<f32>(bitcast<f32>(book), frame, e.ramp, glow / e.keep),
        vec4<f32>(curves.w, seed, soft, e.lit),
    );
}

// Candidates a thread of a workgroup takes (`EMIT_CHUNK` / `EMIT_THREADS`).
const EMIT_EACH: u32 = 4u;
const EMIT_THREADS: u32 = 256u;

@compute @workgroup_size(EMIT_THREADS)
fn cs_emit(@builtin(local_invocation_index) t: u32, @builtin(workgroup_id) group: vec3<u32>) {
    let chunk = chunks[group.x];
    let e = emitters[chunk.emitter];
    // An emitter of several chunks deals its candidates out among them in turn.
    let stride = (min(e.rates + e.bursts, e.drawn) + EMIT_CHUNK - 1u) / EMIT_CHUNK;
    var made: array<Made, EMIT_EACH>;
    for (var n = 0u; n < EMIT_EACH; n++) {
        let i = t + n * EMIT_THREADS;
        var key = EMIT_PADDING;
        made[n] = nothing();
        if (i < chunk.count) {
            made[n] = particle(e, chunk.first + i * stride);
            key = select(EMIT_NOTHING, dot(made[n].a.xyz - params.eye.xyz, params.forward.xyz), made[n].live);
        }
        keys[i] = key;
        order[i] = i;
    }
    workgroupBarrier();
    // Farthest first: a bitonic sort, each thread comparing two pairs a step.
    for (var k = 2u; k <= EMIT_CHUNK; k = k << 1u) {
        for (var j = k >> 1u; j > 0u; j = j >> 1u) {
            for (var p = 0u; p < EMIT_CHUNK / 2u; p += EMIT_THREADS) {
                let q = t + p;
                let i = 2u * j * (q / j) + q % j;
                let partner = i + j;
                let a = keys[i];
                let b = keys[partner];
                let farthest_first = (i & k) == 0u;
                if ((a < b) == farthest_first && a != b) {
                    keys[i] = b;
                    keys[partner] = a;
                    let o = order[i];
                    order[i] = order[partner];
                    order[partner] = o;
                }
            }
            workgroupBarrier();
        }
    }
    for (var n = 0u; n < EMIT_EACH; n++) {
        let i = t + n * EMIT_THREADS;
        place[order[i]] = i;
    }
    workgroupBarrier();
    for (var n = 0u; n < EMIT_EACH; n++) {
        let i = t + n * EMIT_THREADS;
        if (i < chunk.count) {
            // The padding sorted before every candidate: its slots are not the chunk's.
            let at = (chunk.base + place[i] - (EMIT_CHUNK - chunk.count)) * 5u;
            sprites[at] = made[n].a;
            sprites[at + 1u] = made[n].b;
            sprites[at + 2u] = made[n].c;
            sprites[at + 3u] = made[n].d;
            sprites[at + 4u] = made[n].e;
        }
    }
}
