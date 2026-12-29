// Volumes (effects/volumes.blood): bodies of gas marched through per pixel. After vfx.wgsl (the ramps,
// how a soft sprite is laid over the scene); followed by the reader of the depth they stop at
// (vfx_volume_depth.wgsl: the half-resolution target's, where volumes are marched).

@group(2) @binding(0) var volume_noise: texture_3d<f32>;
@group(2) @binding(1) var volume_sampler: sampler;

const VOLUMES: u32 = 16u;

struct VolumeRecord {
    // The world to its own space (it fills the box -1..1), and back.
    to_local: mat4x4<f32>,
    to_world: mat4x4<f32>,
    // rgb: albedo; a: extinction a metre at its heart
    smoke: vec4<f32>,
    // x: ramp, y: emissive, z: how much of it is hot, w: seconds added to its time
    fire: vec4<f32>,
    // x: billows across its radius, y: their kind (0 wisps .. 1 billows), z: erosion, w: warp
    noise: vec4<f32>,
    // xyz: drift, its own units a second; w: swirl about its y, radians a second
    flow: vec4<f32>,
    // x: shape, y: edge softness, z: hollow, w: the shape's own
    shape: vec4<f32>,
    // x: how much a column cools the way its gas travels, y: how much it breaks up that way,
    // z: how ragged it is, w: the radius of its core
    form: vec4<f32>,
    // xyz: its axes' lengths over its radius'; w: its radius, metres
    scale: vec4<f32>,
    // x: the share of the setting's steps it is marched with; y: -1 where it is mirrored; z: the
    // segments of a ray its scene's light is looked up along (0: once, at its centre); w: its
    // opacity (a volume handing over to what stands in for it fades out by it)
    extra: vec4<f32>,
};

struct Volumes {
    // x: steps across a volume, y: steps towards the sun (each volume's share of them and its
    // segments are its own: `extra`)
    march: vec4<f32>,
    records: array<VolumeRecord, 16>,
};

@group(2) @binding(2) var<uniform> volumes: Volumes;

// The most segments a ray's scene light is looked up along (`VolumeRecord.extra.z`).
const VOLUME_SEGMENTS: i32 = 4;

// How much clearer hot gas is than the soot it cools into.
const VOLUME_HOT_CLEAR: f32 = 0.45;
// How far towards the sun its own shadow is looked for, in its own units.
const VOLUME_SHADOW_REACH: f32 = 0.9;

struct VolumeOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) index: u32,
    // The sun's light past the scene's shadows and clouds, at its centre.
    @location(2) @interpolate(flat) sun: vec3<f32>,
    // The local lights' light at its centre, and the way it comes from.
    @location(3) @interpolate(flat) local_light: vec3<f32>,
    @location(4) @interpolate(flat) local_way: vec3<f32>,
    // The sky's light from above and from below.
    @location(5) @interpolate(flat) sky_up: vec3<f32>,
    @location(6) @interpolate(flat) sky_down: vec3<f32>,
    @location(7) @interpolate(flat) fog_keep: vec3<f32>,
    @location(8) @interpolate(flat) fog_add: vec3<f32>,
};

// Its box's faces, two triangles each, wound counter-clockwise seen from outside (the pipeline
// keeps the far ones: one fragment a pixel whether the eye is outside it or in it).
@vertex
fn vs_volume(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> VolumeOut {
    var out: VolumeOut;
    let index = min(instance, VOLUMES - 1u);
    let v = volumes.records[index];
    let face = vertex / 6u;
    let axis = face / 2u;
    let side = f32(face % 2u) * 2.0 - 1.0;
    // The corner of the face's quad: 0 1 2, 0 2 3; the other way round on a face looking down
    // its axis, and in a mirrored volume.
    var order = array<u32, 6>(0u, 1u, 2u, 0u, 2u, 3u);
    if (side * v.extra.y < 0.0) {
        order = array<u32, 6>(0u, 2u, 1u, 0u, 3u, 2u);
    }
    let corner = order[vertex % 6u];
    let a = select(-1.0, 1.0, corner == 1u || corner == 2u);
    let b = select(-1.0, 1.0, corner >= 2u);
    var p = vec3<f32>(side, a, b);
    if (axis == 1u) {
        p = vec3<f32>(b, side, a);
    } else if (axis == 2u) {
        p = vec3<f32>(a, b, side);
    }
    let world = (v.to_world * vec4<f32>(p, 1.0)).xyz;
    let clip = view.view_proj * vec4<f32>(world, 1.0);
    // Its far faces whatever their depth: the fragment writes the depth its ray enters at.
    out.clip = vec4<f32>(clip.xy, clip.w * 0.5, clip.w);
    out.world = world;
    out.index = index;

    let centre = v.to_world[3].xyz;
    let depth = max(-(view.view * vec4<f32>(centre, 1.0)).z, 1e-3);
    out.sun = scene.sun_color.rgb * air_shadow_bare(centre, depth);
    let local = point_gathered(centre);
    out.local_light = soft_lamps(local.light) * PI;
    out.local_way = local.way;
    out.sky_up = sh_irradiance(vec3<f32>(0.0, 1.0, 0.0));
    out.sky_down = sh_irradiance(vec3<f32>(0.0, -1.0, 0.0));
    out.fog_add = apply_fog(vec3<f32>(0.0), centre);
    out.fog_keep = apply_fog(vec3<f32>(1.0), centre) - out.fog_add;
    return out;
}

// ---- shape --------------------------------------------------------------------------------------

struct VolumeShape {
    // How deep under its skin, 0 at the skin to 1 at its heart (below 0: outside it).
    depth: f32,
    // Its own units a whole of that depth is.
    thick: f32,
    // The way out of it, in its own space.
    out: vec3<f32>,
    // How far its gas has travelled from where it comes from, 0..1 (a column: the way its noise
    // drifts along it, down from its top or up from its foot; else 0).
    far: f32,
    // How far from its heart (a ball's middle, a column's axis, a ring's circle), 0..1 at its skin.
    heart: f32,
    // How much of its billows' height it has here (a column breaking up as its gas travels: none
    // where it comes from).
    rough: f32,
};

fn volume_tube(v: VolumeRecord) -> f32 {
    return clamp(select(v.shape.w, 0.25, v.shape.w <= 0.0), 0.02, 0.5);
}

fn volume_shape(p: vec3<f32>, v: VolumeRecord) -> VolumeShape {
    var s: VolumeShape;
    s.far = 0.0;
    s.rough = 1.0;
    let kind = u32(max(v.shape.x, 0.0) + 0.5);
    if (kind == 1u) {
        s.far = clamp(0.5 + 0.5 * p.y * select(-1.0, 1.0, v.flow.y >= 0.0), 0.0, 1.0);
        s.rough = mix(1.0, smoothstep(0.02, 0.3, s.far), clamp(v.form.y, 0.0, 1.0));
        // A column along y: radius 1 at its foot, shape.w of it at its top, closed softly at its ends.
        let radius = max(mix(1.0, clamp(v.shape.w, 0.0, 1.0), p.y * 0.5 + 0.5), 0.03);
        let r = length(p.xz);
        s.heart = r / radius;
        s.depth = (1.0 - r / radius) * smoothstep(0.0, 0.35, 1.0 - abs(p.y));
        s.thick = radius;
        s.out = vec3<f32>(p.x, 0.0, p.z) / max(r, 1e-4);
    } else if (kind == 2u) {
        // A ring in xz: a tube of radius `tube` round a circle of radius 1 - tube.
        let tube = volume_tube(v);
        let r = length(p.xz);
        let q = vec2<f32>(r - (1.0 - tube), p.y);
        let d = length(q);
        s.heart = d / tube;
        s.depth = 1.0 - d / tube;
        s.thick = tube;
        s.out = vec3<f32>(p.x / max(r, 1e-4) * q.x, q.y, p.z / max(r, 1e-4) * q.x) / max(d, 1e-4);
    } else {
        let r = length(p);
        s.heart = r;
        s.depth = 1.0 - r;
        s.thick = 1.0;
        s.out = p / max(r, 1e-4);
    }
    // A shell: nothing deeper than its inner skin, fullest between its skins.
    let hollow = clamp(v.shape.z, 0.0, 0.95);
    if (hollow > 0.0) {
        let full = 1.0 + smoothstep(0.0, 0.3, hollow);
        let outer = s.depth / (1.0 - hollow) * full;
        let inner = (1.0 - hollow - s.depth) / min(hollow, (1.0 - hollow) * 0.5);
        if (inner < outer) {
            s.out = -s.out;
        }
        s.thick = s.thick * (1.0 - hollow) / full;
        s.depth = min(min(outer, inner), 1.0);
    }
    return s;
}

// The span of the eye's ray (from `o` along `d`, its own space) inside its shape's bound: where
// it enters and where it leaves (leaves before it enters: it misses).
fn volume_span(o: vec3<f32>, d: vec3<f32>, v: VolumeRecord) -> vec2<f32> {
    let kind = u32(max(v.shape.x, 0.0) + 0.5);
    let miss = vec2<f32>(1.0, 0.0);
    if (kind == 0u) {
        // A ball of radius 1.
        let a = dot(d, d);
        let b = dot(o, d);
        let c = dot(o, o) - 1.0;
        let disc = b * b - a * c;
        if (disc <= 0.0) {
            return miss;
        }
        let root = sqrt(disc);
        return vec2<f32>((-b - root) / a, (-b + root) / a);
    }
    // A column or a ring: a cylinder of radius 1 about y, between two heights.
    let height = select(1.0, volume_tube(v), kind == 2u);
    var near = -1e30;
    var far = 1e30;
    if (abs(d.y) > 1e-7) {
        let t0 = (-height - o.y) / d.y;
        let t1 = (height - o.y) / d.y;
        near = min(t0, t1);
        far = max(t0, t1);
    } else if (abs(o.y) > height) {
        return miss;
    }
    let a = dot(d.xz, d.xz);
    let b = dot(o.xz, d.xz);
    let c = dot(o.xz, o.xz) - 1.0;
    if (a > 1e-12) {
        let disc = b * b - a * c;
        if (disc <= 0.0) {
            return miss;
        }
        let root = sqrt(disc);
        near = max(near, (-b - root) / a);
        far = min(far, (-b + root) / a);
    } else if (c > 0.0) {
        return miss;
    }
    return vec2<f32>(near, far);
}

// ---- density ------------------------------------------------------------------------------------

// Where in the noise a point of its own space reads, at `time`: in a space that keeps billows
// round however it is stretched, turned about its y (faster towards its axis, a vortex), drifted,
// stretched along its drift where its noise is wisps (tongues, streaks), and warped.
fn volume_noise_at(p: vec3<f32>, v: VolumeRecord, time: f32) -> vec3<f32> {
    var q = p * v.scale.xyz;
    let swirl = v.flow.w;
    if (swirl != 0.0) {
        // (Wound tighter towards its axis: what it turns is drawn out into arms.)
        let turn = swirl * time + clamp(swirl * 3.0, -8.0, 8.0) * (1.0 - min(length(q.xz), 1.0));
        let c = cos(turn);
        let s = sin(turn);
        q = vec3<f32>(q.x * c - q.z * s, q.y, q.x * s + q.z * c);
    }
    let drift = v.flow.xyz * v.scale.xyz;
    q = q - drift * time;
    let speed = length(drift);
    let streak = mix(0.75, 0.0, clamp(v.noise.y, 0.0, 1.0));
    if (speed > 1e-4 && streak > 0.0) {
        let way = drift / speed;
        q = q - way * (dot(q, way) * streak);
    }
    q = q * (v.noise.x * 0.25);
    let warp = clamp(v.noise.w, 0.0, 1.0);
    if (warp > 0.0) {
        q = q + (0.075 * warp) * sin(q.yzx * 6.8 + vec3<f32>(1.7, 4.2, 0.3) + time * 0.7);
        q = q + (0.04 * warp) * sin(q.zxy * 14.3 + vec3<f32>(3.1, 0.9, 5.4) - time * 1.1);
    }
    return q + vec3<f32>(0.37, 0.11, 0.71) * v.fire.w;
}

struct VolumeField {
    // How much of it is here, 0..1.
    density: f32,
    shape: VolumeShape,
    // How deep under its billowed surface, in the shape's depth.
    under: f32,
    // 0..1: what breaks its temperature up.
    vary: f32,
    // 0 in a crease between billows .. 1 on a billow's head.
    head: f32,
    // 0..1: how much of its core is here.
    core: f32,
};

// A billow's height in the shape's depth: about a billow's width.
fn volume_billow(v: VolumeRecord, thick: f32) -> f32 {
    return min(1.0 / (max(v.noise.x, 0.25) * thick), 0.72);
}

// How high the billows stand at a point, 0 in a crease .. 1 on a head, from the noise there.
// Its wisps are soft strands, or (ragged) sharp filaments: where two of the noise's level
// surfaces cross, so threads rather than veils.
fn volume_head(n: vec4<f32>, v: VolumeRecord) -> f32 {
    let strands = smoothstep(0.27, 0.73, n.r);
    let threads = (1.0 - smoothstep(0.02, 0.15, abs(n.r - 0.5))) * (0.3 + 0.7 * (1.0 - smoothstep(0.05, 0.3, abs(n.a - 0.5))));
    let wisps = mix(strands, threads, clamp(v.form.z, 0.0, 1.0));
    return mix(wisps, smoothstep(0.18, 0.98, n.g), clamp(v.noise.y, 0.0, 1.0));
}

// How much of its core is at a point `heart` from its heart: of a column, where its gas comes
// from, gone as it breaks up.
fn volume_core(shape: VolumeShape, v: VolumeRecord) -> f32 {
    let core = clamp(v.form.w, 0.0, 1.0);
    if (core <= 0.0) {
        return 0.0;
    }
    let along = 1.0 - smoothstep(0.08, 0.5, shape.far) * clamp((v.form.x + v.form.y) * 4.0, 0.0, 1.0);
    return (1.0 - smoothstep(core * 0.3, core, shape.heart)) * along;
}

// How deep under its billowed surface a point `depth` under its skin is, the noise there `n`
// (r: wisps, g: billows, a: variation), `fray` the finer billows there (1: none).
fn volume_under(shape: VolumeShape, n: vec4<f32>, fray: f32, v: VolumeRecord) -> f32 {
    let ragged = clamp(v.form.z, 0.0, 1.0);
    // (Sharp filaments stream inside its skin: they do not stand out of it as billows do.)
    let height = volume_billow(v, shape.thick) * shape.rough * mix(1.0, mix(0.3, 1.0, clamp(v.noise.y, 0.0, 1.0)), ragged);
    // Its finer billows: a third of a billow's height, or (ragged) tearing it.
    var under = shape.depth - (1.0 - volume_head(n, v)) * height - (1.0 - fray) * height * mix(0.3, 1.0, ragged);
    // Thinning the way its gas travels, soonest where the variation is low: into tongues.
    under = under - clamp(v.form.y, 0.0, 1.0) * shape.far * shape.far * (0.1 + 1.1 * (1.0 - n.a));
    // Eaten away: all of it lowered, soonest where the variation is low, until nothing is left.
    let erosion = clamp(v.noise.z, 0.0, 1.0);
    under = under - erosion * (0.75 + 0.6 * (1.0 - n.a));
    return under;
}

fn volume_edge(v: VolumeRecord) -> f32 {
    return max(clamp(v.shape.y, 0.0, 1.0), 0.05);
}

// How much of its body is there where the billows stand `head` high: all of it where its noise is
// billows (a solid body with a billowed skin), filaments with clear gas between them where it is
// wisps (tongues of flame, streaks of mist).
fn volume_body(head: f32, v: VolumeRecord) -> f32 {
    // (Sharp filaments stream through a body of their own gas; soft strands through clear air.)
    let between = mix(0.06, 0.3, clamp(v.form.z, 0.0, 1.0));
    return mix(between + (1.0 - between) * head * head, 1.0, clamp(v.noise.y, 0.0, 1.0));
}

// What of it is at `p` (its own space): `lod` the noise's level its steps and pixels ask for.
fn volume_field(p: vec3<f32>, v: VolumeRecord, time: f32, lod: f32) -> VolumeField {
    var f: VolumeField;
    f.shape = volume_shape(p, v);
    f.density = 0.0;
    f.under = f.shape.depth;
    f.vary = 0.5;
    f.head = 1.0;
    f.core = volume_core(f.shape, v);
    f.density = f.core;
    if (f.shape.depth <= 0.0) {
        return f;
    }
    let q = volume_noise_at(p, v, time);
    let n = textureSampleLevel(volume_noise, volume_sampler, q, lod);
    f.vary = n.a;
    f.head = volume_head(n, v);
    // Its coarse surface first: the finer billows are only read near it.
    let coarse = volume_under(f.shape, n, 1.0, v);
    let edge = volume_edge(v);
    if (coarse <= 0.0) {
        f.under = coarse;
        return f;
    }
    var fray = 1.0;
    if (coarse < edge + 0.3 + clamp(v.form.z, 0.0, 1.0) * 0.7) {
        fray = textureSampleLevel(volume_noise, volume_sampler, q * 3.17 + vec3<f32>(0.31, 0.67, 0.13), lod + 1.66).b;
    }
    f.under = volume_under(f.shape, n, fray, v);
    f.density = max(smoothstep(0.0, edge, f.under) * volume_body(f.head * mix(0.55, 1.0, fray), v), f.core);
    return f;
}

// How much of it is at `p`, as its shadow needs it: its coarse billows only.
fn volume_thin(p: vec3<f32>, v: VolumeRecord, time: f32, lod: f32) -> f32 {
    let s = volume_shape(p, v);
    if (s.depth <= 0.0) {
        return 0.0;
    }
    let n = textureSampleLevel(volume_noise, volume_sampler, volume_noise_at(p, v, time), lod);
    return smoothstep(0.0, volume_edge(v), volume_under(s, n, 0.75, v)) * volume_body(volume_head(n, v) * 0.85, v);
}

// How much of it lies between `p` and the sun, along `way` (its own units, a unit long) with
// `metres` to each of them: a few steps growing as they go.
fn volume_shadow(p: vec3<f32>, way: vec3<f32>, metres: f32, v: VolumeRecord, time: f32, lod: f32, steps: i32) -> f32 {
    // Steps growing by half each: their lengths add up to the reach.
    let grow = 1.5;
    var stride = VOLUME_SHADOW_REACH * (grow - 1.0) / (pow(grow, f32(steps)) - 1.0);
    var at = 0.0;
    var sum = 0.0;
    for (var i = 0; i < steps; i = i + 1) {
        let q = p + way * (at + stride * 0.5);
        if (max(abs(q.x), max(abs(q.y), abs(q.z))) > 1.0) {
            break;
        }
        sum = sum + volume_thin(q, v, time, lod + 1.0 + f32(i) * 0.5) * stride;
        at = at + stride;
        stride = stride * grow;
    }
    return sum * metres;
}

// ---- light --------------------------------------------------------------------------------------

// Henyey-Greenstein, 1 where it scatters evenly every way.
fn volume_phase(cos_angle: f32, g: f32) -> f32 {
    return (1.0 - g * g) / pow(max(1.0 + g * g - 2.0 * g * cos_angle, 1e-4), 1.5);
}

// The sun's light scattered towards the eye at a point `depth` of it (optical) from the sun:
// forward and a little back, and the light that reaches it after scattering on the way, each
// bounce further, dimmer and more even (as much dimmer as the smoke is dark).
fn volume_sunlit(depth: f32, cos_sun: f32, albedo: f32) -> f32 {
    var light = 0.0;
    var reach = 1.0;
    var share = 1.0;
    var even = 1.0;
    for (var i = 0; i < 3; i = i + 1) {
        // (Half of it evenly: what a dense body sends back has scattered more than once.)
        let lobes = mix(volume_phase(cos_sun, -0.3 * even), volume_phase(cos_sun, 0.6 * even), 0.6);
        light = light + share * mix(1.0, lobes, 0.5) * exp(-depth * reach);
        reach = reach * 0.4;
        share = share * 0.55 * albedo;
        even = even * 0.5;
    }
    return light;
}

// The depth under its skin over which its temperature climbs from cold to hottest, and the depth
// it starts to climb at: counted in billows (`height`: one's height in the shape's depth), so that
// as it cools (fire.z from 1 to 0) the billows' heads go dark first and the creases between them
// last. All of it hottest at 1; nothing at 0.
fn volume_heat_band(height: f32) -> f32 {
    return clamp(0.65 * height, 0.1, 0.4);
}

fn volume_heat_from(height: f32, hot: f32) -> f32 {
    return mix(1.15 * height, -volume_heat_band(height), clamp(hot, 0.0, 1.0));
}

// How much of it is hot where its gas has travelled `far`: a column's cooling as it goes.
fn volume_hot(far: f32, v: VolumeRecord) -> f32 {
    return clamp(v.fire.z, 0.0, 1.0) * (1.0 - clamp(v.form.x, 0.0, 1.0) * smoothstep(0.0, 0.85, far));
}

// How hot it is at a point `depth` under its skin, `under` its billowed surface, `vary` what
// breaks it up, `hot` of it hot there: 0 cold .. 1 hottest.
fn volume_heat(shape: VolumeShape, under: f32, vary: f32, head: f32, height: f32, hot: f32, v: VolumeRecord) -> f32 {
    let deep = shape.depth - volume_heat_from(height, hot) + (vary - 0.5) * 0.5 * height;
    // Where its noise is wisps, each filament is hottest along its own middle (sharp ones
    // through a body that glows itself).
    let floor = mix(0.15, 0.55, clamp(v.form.z, 0.0, 1.0));
    let filament = mix(floor + (1.0 - floor) * head, 1.0, clamp(v.noise.y, 0.0, 1.0));
    // The top of its ramp (its white heat) is a flash's and a core's: a body part cooled gets
    // as hot as its bright orange.
    let peak = mix(0.6, 1.0, smoothstep(0.6, 1.0, hot));
    // Its very surface is a little cooler than what lies just under it.
    return clamp(deep / volume_heat_band(height), 0.0, 1.0) * mix(0.78, 1.0, smoothstep(0.0, 0.2, under)) * filament * peak;
}

// Interleaved gradient noise (Jimenez): 0..1, even over any few pixels.
fn volume_dither(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

// The view depth of a depth read back (the projection's own: no depth convention assumed).
fn volume_view_depth(depth: f32) -> f32 {
    return view.wind.y / (depth + view.wind.z);
}

struct VolumeFrag {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fs_volume(in: VolumeOut) -> VolumeFrag {
    var out: VolumeFrag;
    let v = volumes.records[min(in.index, VOLUMES - 1u)];
    let eye = view.eye.xyz;
    let ray = normalize(in.world - eye);
    let forward = -vec3<f32>(view.view[0].z, view.view[1].z, view.view[2].z);
    let along = max(dot(ray, forward), 1e-4);
    let o = (v.to_local * vec4<f32>(eye, 1.0)).xyz;
    let d = (v.to_local * vec4<f32>(ray, 0.0)).xyz;
    let span = volume_span(o, d, v);
    // From the eye (or where the ray enters it) to where it leaves, or the scene's depth.
    let t0 = max(span.x, 0.0);
    let t1 = min(span.y, volume_scene_depth(in.clip.xy) / along);
    // The depth it is entered at: what stands wholly before it hides it, sample by sample.
    out.depth = clamp(view.wind.y / max(t0 * along, 1e-4) - view.wind.z, 0.0, 1.0);
    out.color = vec4<f32>(0.0);
    if (t1 <= t0) {
        discard;
    }

    // Steps of its own space: the setting's across its whole width, as many fewer as the span is
    // shorter, never more than its longest way through.
    let steps = max(volumes.march.x * v.extra.x, 4.0);
    let speed = length(d);
    let count = clamp(ceil((t1 - t0) * speed * steps * 0.5), 1.0, steps * 1.75);
    let dt = (t1 - t0) / count;
    // The noise's level: no finer than a step along the ray, nor than a pixel across it.
    let texels = f32(textureDimensions(volume_noise).x) * v.noise.x * 0.25;
    let pixel = 0.5 * (t0 + t1) * along * 2.0 * view.viewport.w / view.viewport.y / max(v.scale.w, 1e-4);
    let lod = max(max(log2(dt * speed * texels) - 1.0, log2(pixel * texels)), 0.0);

    let time = scene.wind.z;
    let albedo = clamp(v.smoke.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let grey = dot(albedo, vec3<f32>(0.3333));
    let thick = max(v.smoke.a, 0.0);
    let emissive = max(v.fire.y, 0.0);
    let radius = max(v.scale.w, 1e-4);
    let sun_way = scene.sun_dir.xyz;
    let sun_local = (v.to_local * vec4<f32>(sun_way, 0.0)).xyz;
    let sun_speed = max(length(sun_local), 1e-6);
    let cos_sun = dot(ray, sun_way);
    let light_steps = i32(volumes.march.y);
    // The scene's light on it: the sun past the scene's shadows and clouds, and the local lights.
    // Once at its centre (the vertex stage's), or (`Full`) where each of a few segments of the ray
    // through it begins, the last where it ends, and blended between: a body half in a
    // building's shadow, or beside a lamp, lit as it stands.
    let segments = clamp(i32(v.extra.z), 0, VOLUME_SEGMENTS);
    var suns: array<vec3<f32>, 5>;
    var locals: array<vec3<f32>, 5>;
    var ways: array<vec3<f32>, 5>;
    var any_sun = dot(in.sun, in.sun);
    if (segments > 0) {
        any_sun = 0.0;
        for (var k = 0; k <= segments; k = k + 1) {
            let at = mix(t0, t1, f32(k) / f32(segments));
            let world = eye + ray * at;
            suns[k] = scene.sun_color.rgb * air_shadow_bare(world, max(at * along, 1e-3));
            let gathered = point_gathered(world);
            locals[k] = soft_lamps(gathered.light) * PI;
            ways[k] = gathered.way;
            any_sun = max(any_sun, dot(suns[k], suns[k]));
        }
    }
    let lit_by_sun = any_sun > 1e-10 && thick > 0.0;
    // What its own fire lights the smoke round it with, from inside.
    let hot = clamp(v.fire.z, 0.0, 1.0);
    let fire_light = vfx_ramp(v.fire.x, 0.5) * 1.6 * emissive;

    var transmit = 1.0;
    var scattered = vec3<f32>(0.0);
    var given = vec3<f32>(0.0);
    // Where a ray comes out of clear air into a body thick enough to show a surface (a step of
    // it hides a tenth of what is behind, or more) it looks for where the body begins, between
    // this step and the one before, and goes on from there: in quarter steps at first, and for as
    // long as it is dense (more than `dense` of it: a step would hide near half). Every step after
    // is then as far under the surface whatever the pixel, so a thick body shows neither the
    // grain of steps begun at random nor their bands. Never more than twice its steps and a few.
    let dense = 0.6 / max(thick * dt, 1e-6);
    let surface = select(2.0, 0.05, thick * dt > 0.1);
    var t = t0 + dt * volume_dither(in.clip.xy);
    var fine = 0;
    var thin = true;
    // The sun's optical depth, marched afresh once the ray has gone a whole step from where it
    // was last (`sun_at`): the quarter steps under a surface take the one before (it changes
    // little over a quarter step, and its march is most of a step's cost).
    var sun_depth = 0.0;
    var sun_at = -1e30;
    for (var i = 0; i < i32(count) * 2 + 16; i = i + 1) {
        if (t >= t1) {
            break;
        }
        let step = select(dt, dt * 0.25, fine > 0);
        let here = t;
        let p = o + d * t;
        let f = volume_field(p, v, time, lod);
        if (f.density <= 0.002) {
            t = t + step;
            fine = fine - 1;
            thin = true;
            continue;
        }
        // (But where the ray begins inside it: there is no surface to find.)
        if (thin && fine <= 0 && f.density > surface
            && (i > 0 || volume_field(o + d * t0, v, time, lod).density <= surface)) {
            var before = max(t - dt, t0);
            var after = t;
            for (var k = 0; k < 4; k = k + 1) {
                let middle = 0.5 * (before + after);
                if (volume_field(o + d * middle, v, time, lod).density > surface) {
                    after = middle;
                } else {
                    before = middle;
                }
            }
            t = after + dt * 0.125;
            fine = 8;
            thin = false;
            continue;
        }
        thin = f.density <= surface;
        t = t + step;
        fine = fine - 1;
        var heat = 0.0;
        let height = volume_billow(v, f.shape.thick);
        let hot_here = volume_hot(f.shape.far, v);
        if (emissive > 0.0 && hot > 0.0) {
            heat = max(volume_heat(f.shape, f.under, f.vary, f.head, height, hot_here, v), f.core) * clamp(hot_here * 8.0, 0.0, 1.0);
        }
        let extinction = thick * f.density * mix(1.0, VOLUME_HOT_CLEAR, heat);
        // (Finely on while it is dense.)
        if (fine <= 0 && f.density > dense) {
            fine = 4;
        }
        // Over a step: how much of it there is to be seen, as what is before it lets through.
        var weight = step;
        if (extinction > 1e-5) {
            weight = (1.0 - exp(-extinction * step)) / extinction;
        }
        weight = weight * transmit;
        // (Black, it gives no light back: none is looked for.)
        if (extinction > 1e-5 && grey > 1e-3) {
            var sun = in.sun;
            var local_light = in.local_light;
            var local_way = in.local_way;
            if (segments > 0) {
                let s = clamp((here - t0) / (t1 - t0), 0.0, 1.0) * f32(segments);
                let k = min(i32(s), segments - 1);
                let w = s - f32(k);
                sun = mix(suns[k], suns[k + 1], w);
                local_light = mix(locals[k], locals[k + 1], w);
                local_way = mix(ways[k], ways[k + 1], w);
            }
            let local_len = length(local_way);
            // Metres under its surface, about: how much of it the sky's and the lamps' light
            // comes through, with what scatters round inside it left as a floor.
            let under = max(f.under, 0.0) * f.shape.thick * radius;
            // Half the sky at the most (the body hides the rest), less in a crease.
            let open = mix(0.14 + 0.3 * grey, 1.0, exp(-thick * under * 1.3)) * (0.25 + 0.35 * f.head);
            let out_way = normalize((v.to_world * vec4<f32>(f.shape.out, 0.0)).xyz + vec3<f32>(0.0, 1e-5, 0.0));
            var light = mix(in.sky_down, in.sky_up, out_way.y * 0.5 + 0.5) * open;
            if (local_len > 1e-4) {
                light = light + local_light * (0.5 + 0.5 * dot(out_way, local_way / local_len)) * open;
            } else {
                light = light + local_light * open;
            }
            if (lit_by_sun) {
                if (here - sun_at >= dt * 0.99) {
                    sun_depth = thick * volume_shadow(p, sun_local / sun_speed, 1.0 / sun_speed, v, time, lod, light_steps);
                    sun_at = here;
                }
                light = light + sun * volume_sunlit(sun_depth, cos_sun, grey);
            }
            if (emissive > 0.0) {
                // From where it is half as hot as it gets, outwards.
                let fire_depth = volume_heat_from(height, hot_here) + 0.5 * volume_heat_band(height);
                let away = max(fire_depth - f.shape.depth, 0.0) * f.shape.thick;
                light = light + fire_light * clamp(hot_here * 5.0, 0.0, 1.0) * (0.6 * exp(-away * radius * thick * 0.7) / (1.0 + 6.0 * away * away));
            }
            scattered = scattered + albedo * light * (extinction * weight);
        }
        if (heat > 0.0) {
            // As much as there is hot gas: no less than a body a radius deep would give.
            let gas = max(extinction, f.density / radius);
            given = given + vfx_ramp(v.fire.x, heat) * (emissive * gas * weight);
        }
        transmit = transmit * exp(-extinction * step);
        if (transmit < 0.02) {
            transmit = 0.0;
            break;
        }
    }
    // Fading out as what stands in for it fades in: its light and its cover alike.
    out.color = vfx_out(scattered + given, 1.0 - transmit, clamp(v.extra.w, 0.0, 1.0), in.fog_keep, in.fog_add);
    return out;
}
