// GPU-driven culling (meshes/gpu_cull.blood), `High` only: each retained placement set's instances are
// tested against every view of the frame (the camera's frustum, each shadow cascade, the shelter map, and
// a copy of the camera's for the initial prepass), and the camera's own view against a
// depth pyramid (Hi-Z) of this frame's prepass too. What survives is written, per view, into that
// view's run of the output buffer, and counted into its indirect draw.
//
// The pyramid holds, per texel, the farthest view depth (metres) of what the prepass drew under
// it: an instance whose nearest point is behind that everywhere it covers is hidden.
// Previous depth may predict the initial prepass. Current-depth testing always rechecks every
// instance and appends missing visible instances to a retry slot, completing depth before AO.
//
// An LOD set (meshes/lods.blood) gives each instance it keeps its level (`pick`, the CPU's
// step for step) and writes it into that level's run, dissolved and giving way as the pick says;
// every mesh of the level is a draw of its own, counting the same instances. The camera's views
// pick from the eye, remembering each instance's pick (`picked`: hysteresis); the depth views
// pick from the eye snapped to a grid, remembering nothing. A level's run is as long as the CPU's
// bound on it this frame: an instance past it is counted out again (`emit`).
//
// The camera's chunks of pages (meshes/chunks.blood) are tested against the pyramid too, each by
// its box, and the command of one that is hidden made to draw nothing (`cs_chunks`).

struct Instance {
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    m3: vec4<f32>,
    tint: vec4<f32>,
};

struct Views {
    // Six planes per view slot (meshes/gpu_cull.blood's MAX_CULL_SLOTS of them) (inside where
    // dot(p.xyz, x) + p.w >= 0; all zero: no plane).
    planes: array<vec4<f32>, 72>,
    // Per slot, a local light's position and reach (a hero shadow's; w 0: not a light's view).
    lights: array<vec4<f32>, 12>,
    // The camera's world → view, and its projection's x and y scales.
    view: mat4x4<f32>,
    // x, y: the projection's scales; z: the margin added to every radius (sway), metres; w: 1
    // when the pyramid holds this frame's prepass.
    params: vec4<f32>,
    // x: the least a caster may look across from a local light, radians (its radius over its
    // distance).
    local: vec4<f32>,
    previous_view: mat4x4<f32>,
    // xy: previous projection scales, z: initial visibility prediction enabled.
    previous: vec4<f32>,
    // The eye the camera's views pick levels of detail from, and the depth views'.
    eye: vec4<f32>,
    depth_eye: vec4<f32>,
};

struct Set {
    // xyz: the mesh's bounding sphere's centre in mesh space; w: its radius.
    sphere: vec4<f32>,
    // Instances in the set, its first indirect draw, its first output instance, its view slots.
    count: u32,
    args: u32,
    out: u32,
    slots: u32,
    flags: u32,
    counter: u32,
    // Arguments from one draw's slots to the next draw's.
    stride: u32,
    // Its levels of detail (0: not an LOD set, drawn whole as level 0).
    levels: u32,
    // Per level: until, within, fade (meshes/lods.blood `Lods`).
    until: array<vec4<f32>, 4>,
    // Per level: its runs' offset from `out`, one run's length, its first draw, its draws.
    runs: array<vec4<u32>, 4>,
    // xyz: the size law; w: the reach.
    size: vec4<f32>,
    // x: the distance instances give way within.
    near: vec4<f32>,
};

@group(0) @binding(0) var<uniform> views: Views;
@group(0) @binding(1) var<storage, read_write> args: array<atomic<u32>>;
@group(0) @binding(2) var<storage, read_write> out: array<Instance>;
@group(0) @binding(3) var hiz: texture_2d<f32>;
@group(0) @binding(4) var<uniform> group_set: Set;
// Set counters, then initial visibility by input index. Cleared before the first dispatch.
@group(0) @binding(5) var<storage, read_write> visibility: array<atomic<u32>>;
@group(1) @binding(0) var<storage, read> input: array<Instance>;
// The CPU's enclosing spheres (meshes/visibility.blood), including sway, one per 32 Morton-ordered
// instances.
@group(1) @binding(1) var<storage, read> clusters: array<vec4<f32>>;
// An LOD set's memory of each instance's pick by the camera's views (0: none yet).
@group(1) @binding(2) var<storage, read_write> picked: array<u32>;
// Specialize at pipeline creation so small sets pay no cluster-test branches or registers.
override clustered: bool = false;

// 0: outside, 1: intersects, 2: wholly inside. A local light still needs the instance's
// angular-size test: an enclosing sphere's angular size cannot reject its members.
fn cluster_view(slot: u32, s: vec4<f32>) -> u32 {
    var inside = true;
    for (var k = 0u; k < 6u; k++) {
        let p = views.planes[slot * 6u + k];
        let d = dot(p.xyz, s.xyz) + p.w;
        if (d < -s.w) { return 0u; }
        // A zero plane imposes no boundary (shelter columns, local-light volumes).
        inside = inside && (d >= s.w || all(p == vec4<f32>(0.0)));
    }
    let light = views.lights[slot];
    if (light.w > 0.0) {
        if (distance(s.xyz, light.xyz) - s.w > light.w) { return 0u; }
        return 1u;
    }
    return select(1u, 2u, inside);
}

// Where an instance's bounding sphere is in the world, and its radius (rotation, translation and
// uniform scale: the transform's w row is not the transform's; it carries the dissolve).
fn world_sphere(i: Instance) -> vec4<f32> {
    let c = group_set.sphere.xyz;
    let centre = i.m0.xyz * c.x + i.m1.xyz * c.y + i.m2.xyz * c.z + i.m3.xyz;
    return vec4<f32>(centre, group_set.sphere.w * length(i.m0.xyz) + views.params.z);
}

fn in_view(slot: u32, s: vec4<f32>) -> bool {
    for (var k = 0u; k < 6u; k++) {
        let p = views.planes[slot * 6u + k];
        if (dot(p.xyz, s.xyz) + p.w < -s.w) {
            return false;
        }
    }
    // A local light's view: only what it reaches, and large enough seen from it (the radius
    // without the sway margin): light/heroes.blood's `HERO_LEAST`, as the CPU's views
    // (meshes/visibility.blood `MeshView.sees`) test it too; meshes/cull_tests.blood holds the two to
    // the same answer.
    let light = views.lights[slot];
    if (light.w > 0.0) {
        let d = distance(s.xyz, light.xyz);
        if (d - s.w > light.w || s.w - views.params.z < views.local.x * d) {
            return false;
        }
    }
    return true;
}

// meshes/lods.blood `LOD_BAND` and the state's bit for an instance beyond its reach.
const LOD_BAND: f32 = 0.05;
const BEYOND: u32 = 256u;

// Where an instance is drawn among an LOD set's levels (meshes/lods.blood `pick`, step for step): its
// level (`levels`: past every one), whether it is drawn there, how far into its level's fade
// (negative: not in it) and whether the next level draws it too, its distance, and what it
// remembers.
struct Pick {
    level: u32,
    drawn: bool,
    fade: f32,
    next: bool,
    distance: f32,
    state: u32,
};

fn pick(i: Instance, eye: vec3<f32>, previous: u32) -> Pick {
    let n = group_set.levels;
    let d = distance(i.m3.xyz, eye);
    let k = min(max(length(i.m0.xyz) * group_set.size.x, group_set.size.y), group_set.size.z);
    var fresh = n;
    for (var l = 0u; l < n; l++) {
        if (d < group_set.until[l].x * k) {
            fresh = l;
            break;
        }
    }
    var level = fresh;
    if (previous != 0u) {
        let p = (previous & 255u) - 1u;
        if (p <= n) {
            var lo = -1.0;
            if (p > 0u) {
                lo = group_set.until[p - 1u].x * k * select(1.0 - LOD_BAND, 1.0, group_set.until[p - 1u].z > 0.0);
            }
            var hi = 3.0e38;
            if (p < n) {
                hi = group_set.until[p].x * k * select(1.0 + LOD_BAND, 1.0, group_set.until[p].z > 0.0);
            }
            if (lo <= d && d < hi) {
                level = p;
            }
        }
    }
    let reach = group_set.size.w * i.m3.w;
    var cut = reach;
    if (level < n) {
        cut = min(reach, group_set.until[level].y * i.m3.w);
    }
    var beyond = d >= cut;
    if (previous != 0u) {
        beyond = select(d >= cut * (1.0 + LOD_BAND), d >= cut * (1.0 - LOD_BAND), (previous & BEYOND) != 0u);
    }
    var p: Pick;
    p.level = level;
    p.drawn = level < n && !beyond;
    p.fade = -1.0;
    p.next = false;
    p.distance = d;
    if (level < n && group_set.until[level].z > 0.0) {
        let f = group_set.until[level].z;
        let top = group_set.until[level].x * k;
        let start = top * (1.0 - f);
        if (d >= start && top * f > 0.0) {
            p.fade = clamp((d - start) / (top * f), 0.0, 1.0);
            p.next = level + 1u < n && d < min(reach, group_set.until[min(level + 1u, 3u)].y * i.m3.w);
        }
    }
    p.state = (level + 1u) | select(0u, BEYOND, beyond);
    return p;
}

// The pick of the camera's views, remembered for the next one.
fn camera_pick(index: u32, instance: Instance) -> Pick {
    let previous = picked[index];
    let p = pick(instance, views.eye.xyz, previous);
    if (p.state != previous) {
        picked[index] = p.state;
    }
    return p;
}

fn depth_pick(instance: Instance) -> Pick {
    return pick(instance, views.depth_eye.xyz, 0u);
}

// `instance` as drawn at its pick's level (`share`: of the dissolve, inside its fade).
fn dressed(instance: Instance, share: f32, p: Pick) -> Instance {
    var o = instance;
    if (p.fade >= 0.0) {
        o.m0.w = share;
    }
    if (p.distance < group_set.near.x) {
        o.m1.w = 1.0;
    }
    return o;
}

// Write `instance` into level `level`'s run of `slot` and count it in each of the level's draws;
// past the run's length it is counted out again (the run then holds as many as it is long). A
// level that draws nothing has no run.
fn emit(slot: u32, level: u32, instance: Instance) {
    let run = group_set.runs[level];
    if (run.w == 0u) {
        return;
    }
    let first = group_set.args + run.z * group_set.stride + slot;
    let n = atomicAdd(&args[first * 5u + 1u], 1u);
    if (n < run.y) {
        out[group_set.out + run.x + slot * run.y + n] = instance;
        for (var m = 1u; m < run.w; m++) {
            atomicAdd(&args[(first + m * group_set.stride) * 5u + 1u], 1u);
        }
    } else {
        atomicSub(&args[first * 5u + 1u], 1u);
    }
}

fn keep(slot: u32, instance: Instance, p: Pick) {
    if (group_set.levels == 0u) {
        emit(slot, 0u, instance);
        return;
    }
    if (p.drawn) {
        emit(slot, p.level, dressed(instance, p.fade, p));
    }
    if (p.next) {
        emit(slot, p.level + 1u, dressed(instance, 1.0 - p.fade, p));
    }
}

// Whether something between `lower` and `upper` on the screen (normalised device coordinates), no
// nearer than `near` metres, may be seen past what the prepass drew: the pyramid level where that
// rectangle, `more` texels wider every way, spans at most two texels each way, and the farthest
// depth there.
fn seen_past(lower: vec2<f32>, upper: vec2<f32>, near: f32, more: f32) -> bool {
    let lo_ndc = clamp(lower, vec2<f32>(-1.0), vec2<f32>(1.0));
    let hi_ndc = clamp(upper, vec2<f32>(-1.0), vec2<f32>(1.0));
    // Normalised device coordinates → texture coordinates (y down).
    let uv_lo = vec2<f32>(lo_ndc.x * 0.5 + 0.5, 0.5 - hi_ndc.y * 0.5);
    let uv_hi = vec2<f32>(hi_ndc.x * 0.5 + 0.5, 0.5 - lo_ndc.y * 0.5);
    let size = vec2<f32>(textureDimensions(hiz, 0));
    let levels = textureNumLevels(hiz);
    let lo0 = vec2<u32>(clamp(uv_lo * size - vec2<f32>(more), vec2<f32>(0.0), size - 1.0));
    let hi0 = vec2<u32>(clamp(uv_hi * size + vec2<f32>(more), vec2<f32>(0.0), size - 1.0));
    var level = 0u;
    // Test the aligned coordinates: even a short span can straddle three mip texels.
    while ((any((hi0 >> vec2<u32>(level)) - (lo0 >> vec2<u32>(level)) > vec2<u32>(1u))) && level + 1u < levels) {
        level++;
    }
    // A level is half the one below rounded down, its last texel of an odd row holding three
    // (hiz.wgsl): past the row's end lies nothing, which would read as nearer than anything.
    // (Worked out, not asked of the texture: llvmpipe answers for one invocation's level alone.)
    let last = max(vec2<u32>(size) >> vec2<u32>(level), vec2<u32>(1u)) - 1u;
    let lo = min(lo0 >> vec2<u32>(level), last);
    let hi = min(hi0 >> vec2<u32>(level), last);
    let far = max(
        max(textureLoad(hiz, lo, i32(level)).r, textureLoad(hiz, vec2<u32>(hi.x, lo.y), i32(level)).r),
        max(textureLoad(hiz, vec2<u32>(lo.x, hi.y), i32(level)).r, textureLoad(hiz, hi, i32(level)).r),
    );
    // Half precision depth, and a margin for it.
    return near <= far * 1.005 + 0.1;
}

// Whether the sphere `s` may be seen past what the prepass drew, by its screen rectangle
// (conservative) and its nearest depth.
fn unoccluded_at(s: vec4<f32>, camera: mat4x4<f32>, scale: vec2<f32>) -> bool {
    if (views.params.w <= 0.0) {
        return true;
    }
    let v = (camera * vec4<f32>(s.xyz, 1.0)).xyz;
    let near = -v.z - s.w;
    if (near <= 0.1) {
        return true;
    }
    // Project the view-space enclosing cube at both near and far depth. Off-axis
    // perspective moves its rectangle's centre too; radius/near alone misses that shift.
    // Using enclosing boxes for both levels also keeps cluster and member queries nested.
    let a = (v.xy - vec2<f32>(s.w)) * scale;
    let b = (v.xy + vec2<f32>(s.w)) * scale;
    let far_depth = -v.z + s.w;
    let lower = min(min(a / near, a / far_depth), min(b / near, b / far_depth));
    let upper = max(max(a / near, a / far_depth), max(b / near, b / far_depth));
    return seen_past(lower, upper, near, 0.0);
}

fn unoccluded(s: vec4<f32>) -> bool {
    return unoccluded_at(s, views.view, views.params.xy);
}

// Kept in `slot`, a depth view (picking as `depth` says) or the prepass's frustum (the camera's
// pick).
fn keep_frustum(slot: u32, index: u32, instance: Instance, sphere: vec4<f32>, depth: Pick) {
    if (views.previous.w <= 0.0 || slot + 1u != group_set.slots) {
        keep(slot, instance, depth);
        return;
    }
    if (views.previous.z > 0.0) {
        atomicAdd(&visibility[group_set.counter], 1u);
        // This is only a prediction. Every rejected instance is retested with current depth.
        if (!unoccluded_at(sphere, views.previous_view, views.previous.xy)) { return; }
        atomicStore(&visibility[group_set.flags + index], 1u);
    }
    var p: Pick;
    if (group_set.levels > 0u) {
        p = camera_pick(index, instance);
    }
    keep(slot, instance, p);
}

// Every view but the camera's own: the cascades, the shelter map, the prepass's frustum.
@compute @workgroup_size(64)
fn cs_frustum(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if (index >= group_set.count) { return; }
    if (!clustered) {
        let instance = input[index];
        let s = world_sphere(instance);
        var depth: Pick;
        if (group_set.levels > 0u) { depth = depth_pick(instance); }
        for (var slot = 1u; slot < group_set.slots; slot++) {
            if (in_view(slot, s)) { keep_frustum(slot, index, instance, s, depth); }
        }
        return;
    }
    // All lanes of each 32-instance cluster read the same bound. Testing it in each lane
    // avoids a workgroup barrier and lets rejected clusters leave before loading transforms.
    let cluster = clusters[index / 32u];
    var instance: Instance;
    var s: vec4<f32>;
    var depth: Pick;
    var loaded = false;
    for (var slot = 1u; slot < group_set.slots; slot++) {
        let state = cluster_view(slot, cluster);
        if (state == 0u) { continue; }
        // All depth views share the same snapped eye. The last slot picks from the camera.
        if (!loaded) {
            instance = input[index];
            s = world_sphere(instance);
            if (group_set.levels > 0u && (views.previous.w <= 0.0 || slot + 1u < group_set.slots)) { depth = depth_pick(instance); }
            loaded = true;
        }
        if (state == 2u || in_view(slot, s)) { keep_frustum(slot, index, instance, s, depth); }
    }
}

// The camera's view: its frustum, then the pyramid.
@compute @workgroup_size(64)
fn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if (index >= group_set.count) { return; }
    var state = 1u;
    if (clustered) {
        let cluster = clusters[index / 32u];
        state = cluster_view(0u, cluster);
        if (state == 0u || !unoccluded(cluster)) { return; }
    }
    let instance = input[index];
    let s = world_sphere(instance);
    if ((state == 2u || in_view(0u, s)) && unoccluded(s)) {
        var p: Pick;
        if (group_set.levels > 0u) { p = camera_pick(index, instance); }
        keep(0u, instance, p);
        if (views.previous.z > 0.0 && atomicLoad(&visibility[group_set.flags + index]) == 0u) {
            // A separate output run lets the retry draw only newly visible geometry.
            keep(group_set.slots, instance, p);
        }
    }
}

// A chunk the camera's frustum holds: its box in the world, and the instances its command draws.
struct Chunk {
    lo: vec3<f32>,
    instances: u32,
    hi: vec3<f32>,
    pad: u32,
};
struct Chunks {
    // x: how many.
    count: vec4<u32>,
    chunks: array<Chunk>,
};
@group(0) @binding(6) var<storage, read> camera_chunks: Chunks;
// The chunks' commands (`DrawIndexedIndirect`, five words each), the camera's first.
@group(0) @binding(7) var<storage, read_write> commands: array<u32>;

// Whether the box may be seen past what the prepass drew. The prepass is half the picture's size
// each way: a texel wider, so what shows by less than a texel past an edge is held to what lies
// beyond the edge, not to the edge.
fn box_unoccluded(lo: vec3<f32>, hi: vec3<f32>) -> bool {
    if (views.params.w <= 0.0) {
        return true;
    }
    var near = 3.0e38;
    var lower = vec2<f32>(3.0e38);
    var upper = vec2<f32>(-3.0e38);
    for (var k = 0u; k < 8u; k++) {
        let corner = select(lo, hi, vec3<bool>((k & 1u) != 0u, (k & 2u) != 0u, (k & 4u) != 0u));
        let v = (views.view * vec4<f32>(corner, 1.0)).xyz;
        if (-v.z <= 0.1) {
            return true;
        }
        near = min(near, -v.z);
        let at = v.xy * views.params.xy / -v.z;
        lower = min(lower, at);
        upper = max(upper, at);
    }
    return seen_past(lower, upper, near, 1.0);
}

@compute @workgroup_size(64)
fn cs_chunks(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= camera_chunks.count.x) { return; }
    let chunk = camera_chunks.chunks[id.x];
    commands[id.x * 5u + 1u] = select(0u, chunk.instances, box_unoccluded(chunk.lo, chunk.hi));
}
