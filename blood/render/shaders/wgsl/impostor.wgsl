// Impostors (meshes/impostor.blood), `High` only: a prop drawn far off as one camera-facing card that
// looks its baked frames up. Each impostor has an atlas of frames on a hemi-octahedral grid
// (IMPOSTOR_FRAMES across) of the prop seen from above the horizon: albedo and coverage in one
// texture; in the other its normal (octahedral, as the frame sees it: its right, its up, towards
// its eye), its depth across its bounding sphere, and its baked occlusion with whether it is a leaf
// (`bake_output`). Both are empty where no prop is, so what a texel holds is already weighed by its
// coverage, whatever filtering or level it is read through.
// A fragment blends the four frames nearest the way it is seen from, each looked up where the
// eye's ray crosses that frame's plane at the level whose texels are a pixel wide, and is lit as
// any surface (sun, sky, its shadow, the atmosphere's fog), at the depth its frame gives.
//
// The quad's four vertices carry the prop's bounding sphere (position: its centre; params.z: its
// radius) and their corner (params.xy); its instances are the prop's own (`MeshInstance`), the
// transform's w row the share dissolved (0: solid), dissolving through the complement of the
// dither its meshes dissolve through, so that in the hand-over each pixel is one or the other.

const IMPOSTOR_FRAMES: f32 = 8.0;
// The atlas's coarsest level (meshes/impostor.blood `IMPOSTOR_LEVELS`, less one).
const IMPOSTOR_COARSEST: f32 = 3.0;

@group(1) @binding(0) var impostor_albedo: texture_2d<f32>;
@group(1) @binding(1) var impostor_normal: texture_2d<f32>;
@group(1) @binding(2) var impostor_sampler: sampler;

struct ImpostorOut {
    @builtin(position) clip: vec4<f32>,
    // The card's point, and the eye's ray through it (world).
    @location(0) world: vec3<f32>,
    @location(1) ray: vec3<f32>,
    // xyz: the sphere's centre (world); w: its radius (world).
    @location(2) sphere: vec4<f32>,
    // The prop's rotation (its columns, unit length).
    @location(3) x_axis: vec3<f32>,
    @location(4) y_axis: vec3<f32>,
    @location(5) z_axis: vec3<f32>,
    @location(6) tint: vec4<f32>,
    @location(7) dissolve: f32,
};

// A direction above the horizon (y >= 0) → its place on the hemi-octahedral grid, 0..1 each way.
fn hemi_octahedron(d: vec3<f32>) -> vec2<f32> {
    let p = vec3<f32>(d.x, max(d.y, 0.0), d.z);
    let q = p.xz / (abs(p.x) + p.y + abs(p.z));
    return vec2<f32>(q.x + q.y, q.x - q.y) * 0.5 + 0.5;
}

// The direction at grid point `uv` (0..1 each way).
fn hemi_direction(uv: vec2<f32>) -> vec3<f32> {
    let e = uv * 2.0 - 1.0;
    let x = (e.x + e.y) * 0.5;
    let z = (e.x - e.y) * 0.5;
    return normalize(vec3<f32>(x, 1.0 - abs(x) - abs(z), z));
}

// A frame's right and up, seen from `f` (towards the eye), as the bake's camera has them.
fn frame_basis(f: vec3<f32>) -> mat2x3<f32> {
    let forward = -f;
    let reference = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, -1.0), abs(f.y) > 0.999);
    let right = normalize(cross(forward, reference));
    return mat2x3<f32>(right, cross(right, forward));
}

@vertex
fn vs_impostor(raw: MeshIn) -> ImpostorOut {
    let v = mesh_in(raw);
    let scale = length(v.m0.xyz);
    let centre = v.m0.xyz * v.position.x + v.m1.xyz * v.position.y + v.m2.xyz * v.position.z + v.m3.xyz;
    let radius = v.params.z * scale;
    // The view's right, up and forward (world), from its world → view rows.
    let right = vec3<f32>(view.view[0][0], view.view[1][0], view.view[2][0]);
    let up = vec3<f32>(view.view[0][1], view.view[1][1], view.view[2][1]);
    let forward = -vec3<f32>(view.view[0][2], view.view[1][2], view.view[2][2]);
    let world = centre + (right * v.params.x + up * v.params.y) * radius;
    let vp = view.view_proj;
    // An orthographic view (a shadow cascade) sees along its forward everywhere.
    let ortho = abs(vp[0][3]) + abs(vp[1][3]) + abs(vp[2][3]) < 1e-6;
    var out: ImpostorOut;
    out.clip = vp * vec4<f32>(world, 1.0);
    out.world = world;
    out.ray = select(world - view.eye.xyz, forward, ortho);
    out.sphere = vec4<f32>(centre, radius);
    out.x_axis = v.m0.xyz / scale;
    out.y_axis = v.m1.xyz / scale;
    out.z_axis = v.m2.xyz / scale;
    out.tint = v.tint;
    out.dissolve = v.m0.w;
    return out;
}

struct ImpostorSample {
    albedo: vec4<f32>,
    // The normal (prop space, any length).
    normal: vec3<f32>,
    // Depth across the sphere (0 nearest its frame's eye), occlusion, how much of it is leaves.
    detail: vec3<f32>,
    // The card's point on the frame that weighs most, in units of the radius, and that frame.
    point: vec3<f32>,
    frame: vec3<f32>,
};

struct ImpostorFrame {
    // The atlas where the ray crosses the frame's plane, and how far along the ray that is.
    uv: vec2<f32>,
    along: f32,
    // Its right, its up and the way to its eye.
    axes: mat3x3<f32>,
};

// Frame `cell` (grid point) where the ray `o + v t` (prop space, units of the radius) crosses its
// plane, to be read at `level`.
fn frame_at(cell: vec2<f32>, o: vec3<f32>, v: vec3<f32>, level: f32) -> ImpostorFrame {
    let f = hemi_direction(cell / (IMPOSTOR_FRAMES - 1.0));
    let t = -dot(o, f) / min(dot(v, f), -1e-3);
    let p = o + v * t;
    let basis = frame_basis(f);
    // Half a texel in from the frame's edge, so filtering never reads the next frame.
    let inset = 0.5 * exp2(ceil(level)) * IMPOSTOR_FRAMES / f32(textureDimensions(impostor_albedo).x);
    let local = clamp(vec2<f32>(dot(p, basis[0]), -dot(p, basis[1])) * 0.5 + 0.5, vec2<f32>(inset), vec2<f32>(1.0 - inset));
    return ImpostorFrame((cell + local) / IMPOSTOR_FRAMES, t, mat3x3<f32>(basis[0], basis[1], f));
}

fn impostor_sample(in: ImpostorOut) -> ImpostorSample {
    let to_prop = transpose(mat3x3<f32>(in.x_axis, in.y_axis, in.z_axis));
    let v = normalize(to_prop * in.ray);
    let o = to_prop * (in.world - in.sphere.xyz) / max(in.sphere.w, 1e-4);
    let grid = hemi_octahedron(-v) * (IMPOSTOR_FRAMES - 1.0);
    let base = clamp(floor(grid), vec2<f32>(0.0), vec2<f32>(IMPOSTOR_FRAMES - 2.0));
    let f = grid - base;
    let weights = vec4<f32>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    let cells = array<vec2<f32>, 4>(base, base + vec2<f32>(1.0, 0.0), base + vec2<f32>(0.0, 1.0), base + vec2<f32>(1.0, 1.0));
    // The card's step from one output pixel to the next (it faces the eye), in the atlas's texels.
    let step = max(length(dpdx(in.world)), length(dpdy(in.world))) * output_pixel();
    let texels = 0.5 * f32(textureDimensions(impostor_albedo).x) / (IMPOSTOR_FRAMES * max(in.sphere.w, 1e-4));
    let level = clamp(log2(step * texels), 0.0, IMPOSTOR_COARSEST);
    var out: ImpostorSample;
    var heaviest = -1.0;
    for (var k = 0; k < 4; k++) {
        let at = frame_at(cells[k], o, v, level);
        let albedo = textureSampleLevel(impostor_albedo, impostor_sampler, at.uv, level);
        let detail = textureSampleLevel(impostor_normal, impostor_sampler, at.uv, level);
        let code = detail.xy / max(albedo.a, 1e-4) * 2.0 - 1.0;
        let kept = detail.w / max(albedo.a, 1e-4);
        let leaf = smoothstep(BAKED_OCCLUSION, 1.0 - BAKED_OCCLUSION, kept);
        let open = clamp((kept - leaf * (1.0 - BAKED_OCCLUSION)) / BAKED_OCCLUSION, 0.0, 1.0);
        let weight = albedo.a * weights[k];
        out.albedo += albedo * weights[k];
        out.normal += at.axes * octahedral_decode(code) * weight;
        out.detail += vec3<f32>(detail.z * weights[k], open * weight, leaf * weight);
        if (weights[k] > heaviest) {
            heaviest = weights[k];
            out.point = o + v * at.along;
            out.frame = at.axes[2];
        }
    }
    let coverage = max(out.albedo.a, 1e-4);
    out.albedo = vec4<f32>(out.albedo.rgb / coverage, out.albedo.a);
    out.detail = out.detail / coverage;
    return out;
}

// Where the surface the sample shows is (world), from its frame's depth.
fn impostor_world(in: ImpostorOut, s: ImpostorSample) -> vec3<f32> {
    let to_prop = transpose(mat3x3<f32>(in.x_axis, in.y_axis, in.z_axis));
    let v = normalize(to_prop * in.ray);
    // Depth 0 is the near side of the sphere (towards the frame's eye), 1 the far side.
    let along = 1.0 - 2.0 * s.detail.x;
    let p = s.point + v * (along / min(dot(v, s.frame), -1e-3));
    let local = clamp(p, vec3<f32>(-1.0), vec3<f32>(1.0));
    let rotate = mat3x3<f32>(in.x_axis, in.y_axis, in.z_axis);
    return in.sphere.xyz + rotate * local * in.sphere.w;
}

// Whether the impostor leaves this pixel to its meshes in the hand-over (see the file's top).
fn impostor_dissolved(pixel: vec2<f32>, dissolve: f32) -> bool {
    return dissolve > 0.0 && 1.0 - ordered_dither(pixel) < dissolve;
}

fn impostor_depth(world: vec3<f32>) -> f32 {
    let clip = view.view_proj * vec4<f32>(world, 1.0);
    return clip.z / clip.w;
}

struct ImpostorFragment {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

// The least cosine an impostor's normal keeps to the eye.
const IMPOSTOR_FACING: f32 = 0.35;

// The normal `baked` in a texel, as light sees it, `v` towards the eye. A texel stands for a handful of
// leaves whose own normals scatter, so none is ever quite edge-on: left as baked, the outline of
// every crown between the eye and a low sun is a grazing mirror, and a far wood looks frosted.
fn impostor_facing(baked: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    return normalize(baked + v * max(IMPOSTOR_FACING - dot(baked, v), 0.0));
}

// The least coverage an impostor shows where multisampling draws part of a pixel. What is fainter is
// mostly the frames parting where they are blended, not leaves.
const IMPOSTOR_FAINTEST: f32 = 0.25;

// Cut where leaf cards are (`scene.wind.w`), or a far crown would be one solid shape and a trunk
// thinner than half a pixel not there at all.
@fragment
fn fs_impostor(in: ImpostorOut) -> ImpostorFragment {
    let s = impostor_sample(in);
    if (s.albedo.a < max(scene.wind.w, IMPOSTOR_FAINTEST) || impostor_dissolved(in.clip.xy, in.dissolve)) {
        discard;
    }
    let world = impostor_world(in, s);
    let rotate = mat3x3<f32>(in.x_axis, in.y_axis, in.z_axis);
    let n = impostor_facing(normalize(rotate * s.normal), normalize(view.eye.xyz - world));
    let base = s.albedo.rgb * in.tint.rgb;
    let open = s.detail.y;
    let leaf = s.detail.z;
    // As `finish_weathered` has it, but for leaves, whose light and weather are `fs_foliage`'s.
    let surface = weathered(base_surface(base, n, n, 0.85, open), world, mix(0.6, 0.3, leaf), mix(0.8, 0.9, leaf));
    let depth = view_depth(world);
    let hidden = surface_occlusion(in.clip.xy, depth);
    let shadow = sun_shadow(world, n, depth) * hidden.y;
    let light = shade_leaves(surface, base, world, hidden.x, shadow, open, leaf);
    var out: ImpostorFragment;
    out.color = vec4<f32>(encode_hdr(apply_fog(light, world)).rgb, s.albedo.a);
    out.depth = impostor_depth(world);
    return out;
}

struct ImpostorPrepass {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fs_impostor_prepass(in: ImpostorOut) -> ImpostorPrepass {
    let s = impostor_sample(in);
    if (s.albedo.a < 0.5 || impostor_dissolved(in.clip.xy, in.dissolve)) {
        discard;
    }
    let world = impostor_world(in, s);
    let rotate = mat3x3<f32>(in.x_axis, in.y_axis, in.z_axis);
    let n = normalize(rotate * s.normal);
    var out: ImpostorPrepass;
    out.color = prepass_output(n, world);
    out.depth = impostor_depth(world);
    return out;
}

@fragment
fn fs_impostor_shadow(in: ImpostorOut) {
    if (impostor_sample(in).albedo.a < 0.5) {
        discard;
    }
}
