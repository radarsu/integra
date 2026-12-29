// Simulated particles stepped on the GPU (effects/vfx_sim_gpu.blood): one dispatch a step, an
// invocation a slot of the pool. Each live particle is stepped as `VfxSimLayer.step` steps it on the
// CPU (line for line: the reference a test holds this to): its air, its flight, the ground under it (its
// layer's grid of heights), what the depth buffer holds (screen-space collision), how it answers
// a hit, its death. An event's children are born in place into the target layer's range of the
// pool (`VfxSimLayer.child`), each event to its cap a step (atomics).
// The hash, the directions and the curl noise's waves come first, from vfx_sample.wgsl.

struct Step {
    // Which of the frame's steps this is, and a step's seconds: each layer runs its own steps
    // from its own age (`VfxSimLayer.start`, `VfxSimLayer.steps`).
    k: u32,
    dt: f32,
    // Whether `depth` holds a depth buffer seen through `view_proj` (else nothing is met there).
    depth_on: u32,
    pad: u32,
    view_proj: mat4x4<f32>,
    inverse: mat4x4<f32>,
    // The depth buffer's size in texels.
    size: vec2<f32>,
    pad2: vec2<f32>,
}

struct Particle {
    position: vec3<f32>,
    born: f32,
    velocity: vec3<f32>,
    life: f32,
    settled: vec3<f32>,
    flags: u32,
    rolls_a: vec4<f32>,
    rolls_b: vec2<f32>,
    id: u32,
    travelled: f32,
}

struct Layer {
    gravity: vec3<f32>,
    drag: f32,
    substeps: u32,
    hit: u32,
    bounce: f32,
    friction: f32,
    rest: f32,
    depth: u32,
    scale: f32,
    flows: u32,
    flow: array<vec4<f32>, 12>,
    on_hit: vec4<u32>,
    on_death: vec4<u32>,
    chance: vec2<f32>,
    seed: u32,
    shape: u32,
    speed: vec2<f32>,
    life: vec2<f32>,
    direction: vec3<f32>,
    kind: u32,
    up: vec3<f32>,
    spread: f32,
    inherit: f32,
    radius: f32,
    first: u32,
    capacity: u32,
    ground: vec4<f32>,
    ground_at: u32,
    start: f32,
    steps: u32,
    pad: u32,
}

@group(0) @binding(0) var<uniform> step: Step;
@group(0) @binding(1) var<storage, read> layers: array<Layer>;
@group(0) @binding(2) var<storage, read_write> particles: array<Particle>;
@group(0) @binding(3) var<storage, read> heights: array<f32>;
// Each block of 64 slots: its layer and its first slot.
@group(0) @binding(4) var<storage, read> blocks: array<vec2<u32>>;
@group(0) @binding(5) var depth: texture_depth_2d;

// What a step alone counts in: a group of its own, as a pass has no more than eight storage
// buffers everywhere (WebGPU's default) and the draw writes two of its own.
// Each range's children spawned so far (where the next goes in its ring; by its first block), kept
// from step to step.
@group(1) @binding(4) var<storage, read_write> heads: array<atomic<u32>>;
// Each layer's events fired this step (hits, deaths): cleared before every step.
@group(1) @binding(5) var<storage, read_write> fired: array<atomic<u32>>;

const ALIVE: u32 = 0x80000000u;
const CHILD: u32 = 0x40000000u;
const FLYING: u32 = 0u;
const SLIDING: u32 = 1u;
const RESTING: u32 = 2u;
const STUCK: u32 = 3u;
const NO_HIT: u32 = 0u;
const BOUNCE: u32 = 1u;
const STICK: u32 = 2u;
const DIE: u32 = 3u;
const NONE: u32 = 0xFFFFFFFFu;
const SETTLE_SPEED: f32 = 0.35;
const REST_SPEED: f32 = 0.06;
const DEPTH_THICKNESS: f32 = 0.35;
const NO_GROUND: f32 = -1e30;

fn curl(p: vec3<f32>, t: f32) -> vec3<f32> {
    var d: array<vec3<f32>, 3>;
    for (var c = 0u; c < 3u; c++) {
        var acc = vec3<f32>(0.0);
        for (var o = 0u; o < 3u; o++) {
            let w = CURL_WAVES[c * 3u + o];
            let octave = CURL_OCTAVES[o];
            let k = octave.x * TAU;
            let arg = k * dot(w.xyz, p) + w.w + t * octave.x;
            acc += w.xyz * (cos(arg) * k * octave.y);
        }
        d[c] = acc;
    }
    let n = 1.0 / (TAU * 1.2);
    return vec3<f32>(d[2].y - d[1].z, d[0].z - d[2].x, d[1].x - d[0].y) * n;
}

struct Air {
    u: vec3<f32>,
    pull: vec3<f32>,
}

fn air(l: Layer, p: vec3<f32>, t: f32) -> Air {
    var out = Air(vec3<f32>(0.0), vec3<f32>(0.0));
    for (var k = 0u; k < min(l.flows, 4u); k++) {
        let head = l.flow[3u * k];
        let b = l.flow[3u * k + 1u].xyz;
        let c = l.flow[3u * k + 2u].xyz;
        if (head.x == 0.0) {
            out.u += curl(p / max(head.z, 1e-4), t * head.w * TAU) * head.y;
        } else if (head.x == 1.0) {
            let radius = max(head.z, 1e-4);
            let r = p - b;
            let across = r - c * dot(r, c);
            let d = length(across);
            if (d > 1e-5) {
                let falloff = select(radius / d, d / radius, d < radius);
                out.u += cross(c, across) * (head.y * falloff / d);
                out.u += across * (-head.w * falloff / d);
            }
        } else if (head.x == 2.0) {
            let gusting = select(1.0, 0.7 + 0.3 * sin(t * head.z * TAU), head.z > 0.0);
            out.u += b * gusting;
        } else {
            let radius = max(head.z, 1e-4);
            let line = c - b;
            let along = dot(line, line);
            let f = select(0.0, clamp(dot(p - b, line) / along, 0.0, 1.0), along > 1e-8);
            let toward = b + line * f - p;
            let d = length(toward);
            if (d > 1e-5) {
                out.pull += toward * (head.y * min(d / radius, 1.0) / d);
            }
        }
    }
    return out;
}

struct Moved {
    p: vec3<f32>,
    v: vec3<f32>,
}

fn flight(p: vec3<f32>, v: vec3<f32>, g: vec3<f32>, drag: f32, u: vec3<f32>, acc: vec3<f32>, h: f32) -> Moved {
    let force = g + acc;
    if (drag > 1e-4) {
        let terminal = force / drag + u;
        let decay = exp(-drag * h);
        return Moved(p + terminal * h + (v - terminal) * ((1.0 - decay) / drag), terminal + (v - terminal) * decay);
    }
    return Moved(p + v * h + force * (0.5 * h * h) + u * h, v + force * h);
}

// The layer's ground: its grid of heights, bilinear, held at its edges (none: nothing).
fn ground(l: Layer, x: f32, z: f32) -> f32 {
    let n = u32(l.ground.w);
    if (n < 2u) {
        return NO_GROUND;
    }
    let fx = clamp((x - l.ground.x) / l.ground.z, 0.0, f32(n - 1u));
    let fz = clamp((z - l.ground.y) / l.ground.z, 0.0, f32(n - 1u));
    let ix = min(u32(floor(fx)), n - 2u);
    let iz = min(u32(floor(fz)), n - 2u);
    let tx = fx - f32(ix);
    let tz = fz - f32(iz);
    let at = l.ground_at + iz * n + ix;
    let a = mix(heights[at], heights[at + 1u], tx);
    let b = mix(heights[at + n], heights[at + n + 1u], tx);
    return mix(a, b, tz);
}

fn ground_normal(l: Layer, p: vec3<f32>) -> vec3<f32> {
    let e = 0.08;
    let dx = ground(l, p.x + e, p.z) - ground(l, p.x - e, p.z);
    let dz = ground(l, p.x, p.z + e) - ground(l, p.x, p.z - e);
    return normalize_or(vec3<f32>(-dx, 2.0 * e, -dz), vec3<f32>(0.0, 1.0, 0.0));
}

fn state(p: Particle) -> u32 {
    return p.flags & 15u;
}

fn set_state(p: ptr<function, Particle>, s: u32) {
    (*p).flags = ((*p).flags & ~15u) | s;
}

fn ends(p: Particle) -> f32 {
    return select(p.life, p.settled.x + p.settled.z, p.settled.x >= 0.0);
}

fn settle(p: ptr<function, Particle>, a: f32, rest: f32) {
    if ((*p).settled.x < 0.0 && rest >= 0.0) {
        (*p).settled = vec3<f32>(a, min(a / (*p).life, 1.0), rest);
    }
}

// The world point the depth buffer holds at texel `t`.
fn seen_at(t: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(step.size);
    let c = clamp(t, vec2<i32>(0), size - vec2<i32>(1));
    let d = textureLoad(depth, c, 0);
    let ndc = vec2<f32>((f32(c.x) + 0.5) / step.size.x * 2.0 - 1.0, 1.0 - (f32(c.y) + 0.5) / step.size.y * 2.0);
    let w = step.inverse * vec4<f32>(ndc, d, 1.0);
    return w.xyz / w.w;
}

struct Seen {
    hit: bool,
    at: vec3<f32>,
    normal: vec3<f32>,
}

// Whether moving from `start` to `to` passed behind the surface the depth buffer holds at `to`
// (within a thickness), and where and what way that surface faces.
fn depth_hit(l: Layer, start: vec3<f32>, to: vec3<f32>, v: vec3<f32>) -> Seen {
    var none = Seen(false, to, vec3<f32>(0.0, 1.0, 0.0));
    if (step.depth_on == 0u || l.depth == 0u) {
        return none;
    }
    let clip = step.view_proj * vec4<f32>(to, 1.0);
    if (clip.w <= 1e-4) {
        return none;
    }
    let ndc = clip.xyz / clip.w;
    if (any(abs(ndc.xy) > vec2<f32>(1.0)) || ndc.z < 0.0 || ndc.z > 1.0) {
        return none;
    }
    let texel = vec2<i32>(i32((ndc.x * 0.5 + 0.5) * step.size.x), i32((0.5 - ndc.y * 0.5) * step.size.y));
    let d = textureLoad(depth, clamp(texel, vec2<i32>(0), vec2<i32>(step.size) - vec2<i32>(1)), 0);
    // Reversed depth (the renderer's, `Mat4.perspective`): what is further is nearer 0.
    if (ndc.z >= d) {
        return none;
    }
    let before = step.view_proj * vec4<f32>(start, 1.0);
    if (before.w > 1e-4 && before.z / before.w < d - 1e-6) {
        // Already behind it: it went behind it, not into it.
        return none;
    }
    let surface = seen_at(texel);
    if (distance(surface, to) > DEPTH_THICKNESS * l.scale) {
        return none;
    }
    let across = seen_at(texel + vec2<i32>(1, 0)) - seen_at(texel - vec2<i32>(1, 0));
    let down = seen_at(texel + vec2<i32>(0, 1)) - seen_at(texel - vec2<i32>(0, 1));
    var n = normalize_or(cross(across, down), vec3<f32>(0.0, 1.0, 0.0));
    if (dot(n, v) > 0.0) {
        n = -n;
    }
    return Seen(true, surface + n * 0.005, n);
}

fn child_id(parent: u32, hit: bool, serial: u32, j: u32) -> u32 {
    let x = emit_hash(parent, 0x51D0u + serial * 2u + select(0u, 1u, hit), j);
    return CHILD | (u32(x * 16777216.0) & 0x3FFFFFC0u) | (j & 63u);
}

// An event of a particle of `parent`: its children born into its target's range.
fn fire(t1: f32, parent: Layer, li: u32, hit: bool, at: vec3<f32>, normal: vec3<f32>, v: vec3<f32>, id: u32, serial: u32) {
    let spec = select(parent.on_death, parent.on_hit, hit);
    let chance = select(parent.chance.y, parent.chance.x, hit);
    if (spec.x == NONE || (hit && serial > spec.w)) {
        return;
    }
    let roll = emit_hash(parent.seed, 40u + select(0u, 1u, hit), id * 16u + serial);
    if (roll >= chance) {
        return;
    }
    let c = layers[spec.x];
    if (c.capacity == 0u) {
        return;
    }
    for (var j = 0u; j < spec.y; j++) {
        if (atomicAdd(&fired[li * 2u + select(1u, 0u, hit)], 1u) >= spec.z) {
            return;
        }
        let cid = child_id(id, hit, serial, j);
        var spot = vec3<f32>(0.0);
        var outward = sphere(emit_hash(c.seed, 3u, cid), emit_hash(c.seed, 4u, cid));
        if (c.shape != 0u) {
            let reach = select(c.radius * pow(emit_hash(c.seed, 5u, cid), 1.0 / 3.0), c.radius, c.shape == 2u);
            spot = outward * reach;
        }
        var dir = c.direction;
        if (c.kind == 0u) {
            dir = outward;
        } else if (c.kind == 1u) {
            dir = sphere(emit_hash(c.seed, 6u, cid), emit_hash(c.seed, 7u, cid));
        } else if (c.kind == 3u) {
            dir = normal;
        }
        dir = stray(dir, c.spread, emit_hash(c.seed, 8u, cid), emit_hash(c.seed, 9u, cid));
        let speed = c.speed.x + (c.speed.y - c.speed.x) * emit_hash(c.seed, 10u, cid);
        var pos = at + spot;
        let floor = ground(c, pos.x, pos.z);
        if (floor > NO_GROUND) {
            pos.y = max(pos.y, floor + 1e-3);
        }
        var made: Particle;
        made.position = pos;
        made.born = t1;
        made.velocity = dir * speed + v * c.inherit;
        made.life = c.life.x + (c.life.y - c.life.x) * emit_hash(c.seed, 1u, cid);
        made.settled = vec3<f32>(-1.0, 0.0, 0.0);
        made.flags = ALIVE;
        made.rolls_a = vec4<f32>(emit_hash(c.seed, 2u, cid), emit_hash(c.seed, 17u, cid), emit_hash(c.seed, 18u, cid), emit_hash(c.seed, 19u, cid));
        made.rolls_b = vec2<f32>(emit_hash(c.seed, 20u, cid), emit_hash(c.seed, 21u, cid));
        made.id = cid;
        made.travelled = 0.0;
        let slot = c.first + atomicAdd(&heads[c.first / 64u], 1u) % c.capacity;
        particles[slot] = made;
    }
}

@compute @workgroup_size(64)
fn cs_step(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
    let block = blocks[group.x];
    let li = block.x;
    let l = layers[li];
    let slot = block.y + local;
    if (slot >= l.first + l.capacity || step.k >= l.steps) {
        return;
    }
    let step_t0 = l.start + f32(step.k) * step.dt;
    let step_t1 = step_t0 + step.dt;
    var p = particles[slot];
    if ((p.flags & ALIVE) == 0u || p.born >= step_t1) {
        return;
    }
    let t0 = max(step_t0, p.born);
    let n = max(l.substeps, 1u);
    let h = (step_t1 - t0) / f32(n);
    if (h <= 0.0) {
        return;
    }
    for (var k = 0u; k < n; k++) {
        let ta = t0 + h * f32(k);
        let a1 = ta + h - p.born;
        if (a1 > ends(p)) {
            fire(step_t1, l, li, false, p.position, l.up, p.velocity, p.id, 0u);
            p.flags &= ~ALIVE;
            break;
        }
        let s = state(p);
        if (s == RESTING || s == STUCK) {
            continue;
        }
        let before = p.position;
        let wind = air(l, p.position, ta);
        let moved = flight(p.position, p.velocity, l.gravity, l.drag, wind.u, wind.pull, h);
        var q = moved.p;
        var v = moved.v;
        var hit = false;
        var n_hit = vec3<f32>(0.0, 1.0, 0.0);
        if (l.hit != NO_HIT) {
            let floor = ground(l, q.x, q.z);
            if (s == SLIDING) {
                if (floor > NO_GROUND) {
                    let gn = ground_normal(l, q);
                    let into = dot(v, gn);
                    if (into < 0.0) {
                        v -= gn * into;
                    }
                    q.y = floor;
                    v *= exp(-l.friction * 8.0 * h);
                    if (length(v) < REST_SPEED * l.scale) {
                        set_state(&p, RESTING);
                        v = vec3<f32>(0.0);
                    }
                } else {
                    set_state(&p, FLYING);
                }
            } else if (floor > NO_GROUND && q.y < floor) {
                n_hit = ground_normal(l, q);
                q.y = floor;
                hit = dot(v, n_hit) < 0.0;
            } else {
                let seen = depth_hit(l, before, q, v);
                if (seen.hit && dot(v, seen.normal) < 0.0) {
                    q = seen.at;
                    n_hit = seen.normal;
                    hit = true;
                }
            }
        }
        if (hit) {
            let into = dot(v, n_hit);
            p.flags = (p.flags & ~(255u << 4u)) | (min(((p.flags >> 4u) & 255u) + 1u, 255u) << 4u);
            var dies = false;
            if (l.hit == DIE) {
                dies = true;
            } else if (l.hit == STICK) {
                set_state(&p, STUCK);
                settle(&p, a1, l.rest);
                v = vec3<f32>(0.0);
            } else {
                let along = v - n_hit * into;
                let back = -into * l.bounce;
                if (back < SETTLE_SPEED * l.scale) {
                    set_state(&p, SLIDING);
                    settle(&p, a1, l.rest);
                    v = along * (1.0 - l.friction);
                } else {
                    v = along * (1.0 - l.friction) + n_hit * back;
                }
            }
            p.travelled += length(q - before);
            p.position = q;
            p.velocity = v;
            fire(step_t1, l, li, true, q, n_hit, v, p.id, (p.flags >> 4u) & 255u);
            if (dies) {
                fire(step_t1, l, li, false, q, n_hit, v, p.id, 0u);
                p.flags &= ~ALIVE;
                break;
            }
            continue;
        }
        p.travelled += length(q - before);
        p.position = q;
        p.velocity = v;
    }
    particles[slot] = p;
}

// ---------------------------------------------------------------------------------------------
// Drawing: each slot of a layer's range written, at the layer's place in the frame's back-to-front
// order (`VfxSimLook.out`), as a soft particle (data/particles.blood `Particle`, nineteen floats) or a
// flipbook sprite (data/vfx.blood `VfxSprite`, twenty), drawn by those pipelines among the other soft
// sprites (base/soft_order.blood); what draws nothing is written with no size. `draw_run` of
// vfx/pools.blood, line for line, but for a trail, which is drawn as a streak along the particle's flight.

struct Look {
    age: f32,
    at: f32,
    keep: f32,
    intensity: f32,
    sprite: u32,
    flat: u32,
    stretch: f32,
    param: f32,
    size_random: vec2<f32>,
    spin: vec2<f32>,
    spin_rate: vec2<f32>,
    scale: f32,
    curves: u32,
    colors: u32,
    out: u32,
    kind: u32,
    book: u32,
    fps: f32,
    frame_span: f32,
    ramp: f32,
    lit: f32,
    soft: f32,
    count: f32,
    frame_from: f32,
    pad0: f32,
    centre: vec3<f32>,
    size_mean: f32,
}

@group(1) @binding(0) var<storage, read> looks: array<Look>;
@group(1) @binding(1) var<storage, read> rows: array<vec4<f32>>;
@group(1) @binding(2) var<storage, read_write> drawn: array<f32>;
@group(1) @binding(3) var<storage, read_write> sprites: array<f32>;

const ROW: u32 = 32u;
const SPRITE_FLAT: u32 = 0x10000u;

fn row_at(row: u32, x: f32) -> vec4<f32> {
    let at = clamp(x, 0.0, 1.0) * f32(ROW - 1u);
    let i = min(u32(floor(at)), ROW - 2u);
    let f = at - f32(i);
    return mix(rows[row * ROW + i], rows[row * ROW + i + 1u], f);
}

fn nothing(k: Look, i: u32) {
    if (k.kind == 1u) {
        for (var n = 0u; n < 20u; n++) {
            sprites[i * 20u + n] = 0.0;
        }
    } else {
        for (var n = 0u; n < 19u; n++) {
            drawn[i * 19u + n] = 0.0;
        }
    }
}

@compute @workgroup_size(64)
fn cs_draw(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
    let block = blocks[group.x];
    let li = block.x;
    let l = layers[li];
    let k = looks[li];
    let slot = block.y + local;
    if (slot >= l.first + l.capacity) {
        return;
    }
    let i = k.out + (slot - l.first);
    let q = particles[slot];
    let a = k.age - q.born;
    if ((q.flags & ALIVE) == 0u || a < 0.0 || a > ends(q) || (k.keep < 1.0 && q.rolls_a.x >= k.keep) || k.keep <= 0.0) {
        nothing(k, i);
        return;
    }
    // Carried on from its last step to the age (on a surface, by its velocity alone).
    let rem = max(k.age - k.at, 0.0);
    var p = q.position;
    var v = vec3<f32>(0.0);
    let s = state(q);
    if (s == FLYING) {
        let wind = air(l, q.position, k.at);
        let moved = flight(q.position, q.velocity, l.gravity, l.drag, wind.u, wind.pull, rem);
        p = moved.p;
        v = moved.v;
    } else if (s == SLIDING) {
        p = q.position + q.velocity * rem;
        v = q.velocity;
    }
    let floor = ground(l, p.x, p.z);
    if (floor > NO_GROUND && (p.y < floor || s == SLIDING)) {
        p.y = floor;
    }
    // Where its curves are.
    var u = clamp(a / q.life, 0.0, 1.0);
    if (q.settled.x >= 0.0) {
        u = select(1.0, clamp(q.settled.y + (1.0 - q.settled.y) * max((a - q.settled.x) / q.settled.z * 2.0 - 1.0, 0.0), 0.0, 1.0), q.settled.z > 0.0);
    }
    let c = row_at(k.curves, u);
    let size = c.x * (k.size_random.x + (k.size_random.y - k.size_random.x) * q.rolls_a.y) * k.scale;
    let alpha = clamp(c.y * k.intensity, 0.0, 1.0);
    if (size <= 0.0 || alpha <= 0.0) {
        nothing(k, i);
        return;
    }
    let color = row_at(k.colors, u).xyz;
    let glow = c.z * k.intensity;
    let spin = k.spin.x + (k.spin.y - k.spin.x) * q.rolls_a.z + (k.spin_rate.x + (k.spin_rate.y - k.spin_rate.x) * q.rolls_a.w) * a;
    let bright = 1.0 / k.keep;
    let thick = select(alpha, 1.0 - pow(1.0 - alpha, 1.0 / k.keep), k.keep < 1.0);
    let seed = 0.001 + 0.998 * q.rolls_b.x;
    if (k.kind == 1u) {
        // A flipbook sprite.
        var frame = k.frame_from + u * k.frame_span;
        if (k.fps >= 0.0) {
            frame = k.frame_from + q.rolls_b.y * k.frame_span + a * k.fps;
        }
        var axis = vec3<f32>(0.0);
        var book = k.book;
        if (k.flat != 0u) {
            axis = vec3<f32>(0.0, 1.0, 0.0);
            book = book | SPRITE_FLAT;
        } else if (k.stretch > 0.0) {
            axis = v * k.stretch;
        }
        let soft = select(min(size, 1.5) * 0.6, k.soft, k.soft >= 0.0);
        let out = array<f32, 20>(
            p.x, p.y, p.z, size,
            color.x, color.y, color.z, thick,
            axis.x, axis.y, axis.z, spin,
            bitcast<f32>(book), frame, k.ramp, glow * bright,
            c.w, seed, soft, k.lit,
        );
        for (var n = 0u; n < 20u; n++) {
            sprites[i * 20u + n] = out[n];
        }
        return;
    }
    let emits = select(0.0, 1.0, glow > 0.0 || (k.sprite != 1u && k.sprite != 4u));
    let light = select(color, color * glow * bright, glow > 0.0);
    var stretch = vec3<f32>(0.0);
    if (k.sprite == 2u || k.sprite == 4u) {
        stretch = v * k.stretch;
    }
    let normal = select(vec3<f32>(0.0), vec3<f32>(0.0, 1.0, 0.0), k.flat != 0u);
    var param = k.param;
    if (param < 0.0) {
        param = array<f32, 6>(0.35, 0.3, 0.0, 0.15, 0.0, 0.35)[min(k.sprite, 5u)];
    }
    let out = array<f32, 19>(
        p.x, p.y, p.z, size,
        light.x, light.y, light.z, thick,
        stretch.x, stretch.y, stretch.z, bitcast<f32>(k.sprite),
        normal.x, normal.y, normal.z, spin,
        seed, param, emits,
    );
    for (var n = 0u; n < 19u; n++) {
        drawn[i * 19u + n] = out[n];
    }
}
