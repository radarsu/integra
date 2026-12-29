// Shattered meshes (effects/shatter_gpu.blood): an object's pieces, one mesh ordered by fragment, each
// vertex carrying its fragment's centroid, size and index, drawn instanced with the object's launch. Each
// piece's motion is a pure function of the launch and its age (shatter_motion.wgsl
// `shatter_pose`); the shadings drawn in world space are laid out where each point was at rest
// and turned with its piece, so a tumbling piece carries its pattern with it.
//
// Attributes: the vertex's own at 0..4 (a mesh's) or 0..6 (a building's), its fragment at 7..8,
// the launch at 9..15: sixteen at most, as WebGL2 guarantees.

// A vertex's fragment: its centroid (mesh space) and size, and its index.
struct FragmentIn {
    @location(7) fragment: vec4<f32>,
    @location(8) index: u32,
};

// The object's launch, per instance (effects/shatter.blood `LaunchRow`).
struct LaunchIn {
    @location(9) turn: vec4<f32>,
    @location(10) place: vec4<f32>,
    @location(11) impact: vec4<f32>,
    @location(12) push: vec4<f32>,
    @location(13) carried: vec4<f32>,
    @location(14) timing: vec4<f32>,
    @location(15) ground: vec4<f32>,
};

fn launch_of(l: LaunchIn) -> Launch {
    return Launch(l.turn, l.place, l.impact, l.push, l.carried, l.timing, l.ground);
}

// Where a point of a piece is drawn and where it was at rest (world), the piece's turn since it
// broke, and the share of it dissolved.
struct Placed {
    world: vec3<f32>,
    rest: vec3<f32>,
    turn: vec4<f32>,
    dissolve: f32,
};

fn shatter_place(position: vec3<f32>, f: FragmentIn, l: Launch) -> Placed {
    let pose = shatter_pose(l, f.fragment.xyz, f.fragment.w, f.index);
    let rest = l.place.xyz + quat_rotate(l.turn, position * l.place.w);
    let offset = quat_rotate(l.turn, (position - f.fragment.xyz) * l.place.w);
    // Held whole, a point is put where the whole puts it (not by way of its piece's centroid,
    // which rounds differently piece by piece): pieces meet without a crack.
    let world = select(pose.at + quat_rotate(pose.turn, offset), rest, l.timing.x <= l.timing.y);
    return Placed(world, rest, pose.turn, pose.dissolve);
}

// Where a point of a piece is drawn into a shadow map: as in the scene, drawn in towards its
// centroid as the piece dissolves, so its shadow thins away with it.
fn shatter_shadow_point(position: vec3<f32>, f: FragmentIn, l: Launch) -> vec3<f32> {
    let pose = shatter_pose(l, f.fragment.xyz, f.fragment.w, f.index);
    let offset = quat_rotate(l.turn, (position - f.fragment.xyz) * l.place.w);
    let rest = l.place.xyz + quat_rotate(l.turn, position * l.place.w);
    return select(pose.at + quat_rotate(pose.turn, offset) * (1.0 - pose.dissolve), rest, l.timing.x <= l.timing.y);
}

// A surface worked out where its piece was at rest, turned with it.
fn turned(s: Surface, q: vec4<f32>) -> Surface {
    var out = s;
    out.n = quat_rotate(q, s.n);
    out.geometric = quat_rotate(q, s.geometric);
    return out;
}

fn unturn(q: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(-q.xyz, q.w);
}

// ---- meshes: plain, stone, ground -----------------------------------------------------------

// `MeshOut` (whose locations it keeps: the plain shading and the prepass read it as one), then
// where the point was at rest and its piece's turn.
struct ShatterOut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) material: vec2<f32>,
    @location(4) params: vec3<f32>,
    @location(5) anchor: vec3<f32>,
    @location(6) dissolve: f32,
    @location(7) thin: f32,
    @location(8) gives_way: f32,
    @location(9) glow: f32,
    @location(10) rest: vec3<f32>,
    @location(11) @interpolate(flat) turn: vec4<f32>,
};

@vertex
fn vs_shatter(raw: ShatterMeshIn, f: FragmentIn, launch: LaunchIn) -> ShatterOut {
    let v = shatter_mesh_in(raw);
    let l = launch_of(launch);
    let p = shatter_place(v.position, f, l);
    var out: ShatterOut;
    out.clip = view.view_proj * vec4<f32>(p.world, 1.0);
    out.world = p.world;
    out.normal = quat_rotate(p.turn, quat_rotate(l.turn, v.normal));
    out.color = v.color;
    out.material = vec2<f32>(l.ground.z, v.occlusion_sway.x);
    out.params = v.params;
    out.anchor = l.place.xyz;
    out.dissolve = p.dissolve;
    out.glow = l.ground.w;
    out.rest = p.rest;
    out.turn = p.turn;
    return out;
}

@vertex
fn vs_shatter_shadow(raw: ShatterMeshIn, f: FragmentIn, launch: LaunchIn) -> @builtin(position) vec4<f32> {
    return view.view_proj * vec4<f32>(shatter_shadow_point(raw.position, f, launch_of(launch)), 1.0);
}

// The fragment as it was at rest: where the world-space shadings lay their pattern out.
fn shatter_rest(in: ShatterOut) -> MeshOut {
    var out: MeshOut;
    out.clip = in.clip;
    out.world = in.rest;
    out.normal = quat_rotate(unturn(in.turn), in.normal);
    out.color = in.color;
    out.material = in.material;
    out.params = in.params;
    out.anchor = in.anchor;
    out.dissolve = in.dissolve;
    out.glow = in.glow;
    return out;
}

@fragment
fn fs_shatter_stone(in: ShatterOut) -> @location(0) vec4<f32> {
    let rest = shatter_rest(in);
    var s = turned(stone_surface(rest), in.turn);
    s.emissive = s.emissive + hot_rock(s.base, in.glow);
    if (mesh_gone(rest)) {
        discard;
    }
    return finish_weathered(s, in.world, in.clip.xy, 0.6, 1.0);
}

@fragment
fn fs_shatter_ground(in: ShatterOut) -> @location(0) vec4<f32> {
    let rest = shatter_rest(in);
    var s = turned(ground_surface(rest), in.turn);
    s.emissive = s.emissive + hot_rock(s.base, in.glow);
    if (mesh_gone(rest)) {
        discard;
    }
    return finish_weathered(s, in.world, in.clip.xy, 1.0, 1.0);
}

// ---- buildings ------------------------------------------------------------------------------

// `BuiltOut` (whose locations it keeps), then where the point was at rest, its piece's turn and
// the share of it dissolved.
struct ShatterBuiltOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) frame: vec4<f32>,
    @location(4) @interpolate(flat) height: f32,
    @location(5) @interpolate(flat) surface: vec4<f32>,
    @location(6) @interpolate(flat) codes: vec2<u32>,
    @location(7) light: vec2<f32>,
    @location(8) rest: vec3<f32>,
    @location(9) @interpolate(flat) turn: vec4<f32>,
    @location(10) dissolve: f32,
};

@vertex
fn vs_shatter_built(raw: ShatterBuiltIn, f: FragmentIn, launch: LaunchIn) -> ShatterBuiltOut {
    let v = shatter_built_in(raw);
    let l = launch_of(launch);
    let p = shatter_place(v.position, f, l);
    var out: ShatterBuiltOut;
    out.clip = view.view_proj * vec4<f32>(p.world, 1.0);
    out.world = p.world;
    out.normal = quat_rotate(p.turn, quat_rotate(l.turn, v.normal));
    out.color = v.color;
    out.frame = vec4<f32>(v.frame.xy, v.ends);
    out.height = v.frame.z;
    out.surface = vec4<f32>(l.ground.z, v.surface.z + l.place.y, v.surface.x, v.surface.y);
    out.codes = v.codes.xy;
    out.light = vec2<f32>(f32(v.codes.z & 65535u), f32(v.codes.z >> 16u)) / 65535.0;
    out.rest = p.rest;
    out.turn = p.turn;
    out.dissolve = p.dissolve;
    return out;
}

@vertex
fn vs_shatter_built_shadow(raw: ShatterBuiltIn, f: FragmentIn, launch: LaunchIn) -> @builtin(position) vec4<f32> {
    return view.view_proj * vec4<f32>(shatter_shadow_point(raw.position, f, launch_of(launch)), 1.0);
}

@fragment
fn fs_shatter_built(in: ShatterBuiltOut) -> @location(0) vec4<f32> {
    if (dissolved(in.clip.xy, in.dissolve)) {
        discard;
    }
    var rest: BuiltOut;
    rest.clip = in.clip;
    rest.world = in.rest;
    rest.normal = quat_rotate(unturn(in.turn), in.normal);
    rest.color = in.color;
    rest.frame = in.frame;
    rest.height = in.height;
    rest.surface = in.surface;
    rest.codes = in.codes;
    rest.light = in.light;
    let b = built_surface(rest);
    return finish_weathered(turned(b.surface, in.turn), in.world, in.clip.xy, 0.8 * b.weathers, b.weathers);
}

@fragment
fn fs_shatter_built_prepass(in: ShatterBuiltOut) -> @location(0) vec4<f32> {
    if (dissolved(in.clip.xy, in.dissolve)) {
        discard;
    }
    return prepass_output(normalize(in.normal), in.world);
}
