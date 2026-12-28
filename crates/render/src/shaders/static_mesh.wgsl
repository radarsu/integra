// Static meshes: caller-built triangle meshes drawn instanced, each mesh with one of the
// shadings of `Shading` in static_mesh.rs:
//   plain    its vertex colour
//   ground   natural ground: rock, soil and grass layers drawn procedurally in world space,
//            mixed by the vertex's weights and by their own relief, decals over it
//   bark     furrowed bark along the branch
//   stone    weathered stone: grain, pits, speckle and lichen in world space, moss
//   foliage  leaf cards cut out procedurally (broad leaves, needles or one blade), two-sided,
//            translucent, dissolving between the camera and its subject; blades kept about a
//            pixel wide and out of the prepass
//   textured a scan's own maps (base colour, normal, ORM: group 1), its normal map's frame from
//            screen-space derivatives
//   layered  a rigid scan with an overlay: a second set of maps at coordinates of its own, laid
//            over the first by its alpha (pipelines of their own, built once one is uploaded)
//   water    blended over the scene: waves, sky reflections, sun glints, depth and shore
//   fall     a waterfall, blended after the water: glassy at its lip, white strands scrolling
//            down it as fast as it falls, holed, frayed and misting out at its foot; its veil of
//            spray and the wet rock behind it (static_mesh/falls.wgsl)
//   built    a building's surfaces: its material's dressing (dress.wgsl) laid out in each face's
//            frame from its lowest edge, its own roughness, its arrises worn, weathered as its
//            weathering says, glowing where the dressing glows, decals over it
// Every vertex can sway in the wind and carries a baked occlusion. Entry points for the main
// pass, the ambient-occlusion prepass and the shadow pass.

// A static mesh's vertex and its instance, as the vertex shaders read them: decoded from the
// uploaded format (`mesh_in`: static_mesh/packed.wgsl or static_mesh/unpacked.wgsl, as
// `Settings::packed_vertices` has it; static_mesh.rs, *Vertex formats*).
struct MeshVertex {
    position: vec3<f32>,
    normal: vec3<f32>,
    color: vec3<f32>,
    // x: baked occlusion, y: sway
    occlusion_sway: vec2<f32>,
    params: vec3<f32>,
    // per instance: mesh space -> world as four columns (rotation, translation, uniform scale),
    // then tint (rgb) and gloss (a)
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    m3: vec4<f32>,
    tint: vec4<f32>,
};

struct MeshOut {
    // Invariant: the depth-first draws (`fs_depth_first`, `fs_foliage_depth`) and the shading
    // drawn over them at equal depth must place every fragment at the very same depth.
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    // x: gloss 0..1; y: baked occlusion
    @location(3) material: vec2<f32>,
    @location(4) params: vec3<f32>,
    // Where the instance stands: variation per plant or stone.
    @location(5) anchor: vec3<f32>,
    // The share of it dissolved (the transform's w row: `MeshInstance::dissolved`).
    @location(6) dissolve: f32,
    // How much fainter a blade card is drawn than it covers, widened to a pixel (`widen_blade`).
    @location(7) thin: f32,
    // 1 where the instance gives way to the camera's subject (the transform's w row:
    // `MeshInstance::giving_way`), else 0.
    @location(8) gives_way: f32,
    // How hot it glows (the transform's w row: `MeshInstance::glowing`, an effect's debris), else 0;
    // under 0, it is the map's ground (`MeshInstance::of_land`), which may be read from its bake.
    @location(9) glow: f32,
};

// Pretransformed rigid geometry needs no instance attributes or per-vertex matrix/wind work.
// The spare sway channel stores gloss; these meshes never animate or use their original anchor.
// Decoded by `merged_in` and `merged_plain_in` (plain sets have no params).
struct MergedVertex {
    position: vec3<f32>,
    normal: vec3<f32>,
    color: vec3<f32>,
    occlusion_gloss: vec2<f32>,
    params: vec3<f32>,
};
@vertex fn vs_merged_plain(raw: MergedPlainIn) -> MeshOut {
    let v = merged_plain_in(raw);
    var out: MeshOut;
    out.clip = view.view_proj * vec4<f32>(v.position, 1.0);
    out.world = v.position;
    out.normal = normalize(v.normal);
    out.color = v.color;
    out.material = vec2<f32>(clamp(v.occlusion_gloss.y, 0.0, 1.0), v.occlusion_gloss.x);
    return out;
}
@vertex fn vs_merged(raw: MergedIn) -> MeshOut {
    let v = merged_in(raw);
    var out: MeshOut;
    out.clip = view.view_proj * vec4<f32>(v.position, 1.0);
    out.world = v.position;
    out.normal = normalize(v.normal);
    out.color = v.color;
    out.material = vec2<f32>(clamp(v.occlusion_gloss.y, 0.0, 1.0), v.occlusion_gloss.x);
    out.params = v.params;
    out.anchor = vec3<f32>(0.0);
    return out;
}
@vertex fn vs_merged_shadow(raw: MergedIn) -> @builtin(position) vec4<f32> {
    return view.view_proj * vec4<f32>(raw.position, 1.0);
}
@vertex fn vs_merged_plain_shadow(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return view.view_proj * vec4<f32>(position, 1.0);
}

fn mesh_world(v: MeshVertex) -> vec3<f32> {
    let m = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    let world = (m * vec4<f32>(v.position, 1.0)).xyz;
    // A bigger plant's tips move further.
    let size = length(v.m0.xyz);
    if (baking() != 0u) {
        return world;
    }
    return world + wind_offset(world, v.m3.xyz, v.occlusion_sway.y * size * view.wind.x);
}

@vertex
fn vs_mesh(raw: MeshIn) -> MeshOut {
    return mesh_out(mesh_in(raw));
}

@vertex fn vs_textured(raw: TexturedIn) -> MeshOut {
    return mesh_out(textured_in(raw));
}
// Its depth alone, drawn first in the scene pass (solid draws only, static_mesh.rs): at the very
// depth `vs_textured` puts it.
@vertex fn vs_textured_first(raw: TexturedIn) -> @builtin(position) @invariant vec4<f32> {
    return mesh_out(textured_in(raw)).clip;
}
@vertex fn vs_textured_shadow(raw: TexturedIn) -> @builtin(position) vec4<f32> {
    return view.view_proj * vec4<f32>(mesh_world(textured_in(raw)), 1.0);
}

// A layered scan's vertex (scenery.rs `upload_layered_mesh`): a textured mesh's, rigid, whose
// (occlusion, sway) slot holds its overlay's coordinates, decoded by `layered_in` (its occlusion
// kept elsewhere, its sway 0), so no pass moves it in the wind. Only the scene's pass carries
// those coordinates on (`LayeredOut`, read by `fs_layered`); the prepass reads a `MeshOut` and
// the shadow maps a position, as a textured mesh's.
struct LayeredOut {
    // `MeshOut`'s, then the overlay's coordinates (an entry point's output cannot nest structs).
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
    @location(10) layer_uv: vec2<f32>,
};
@vertex fn vs_layered(raw: TexturedIn) -> LayeredOut {
    let o = mesh_out(layered_in(raw));
    return LayeredOut(
        o.clip, o.world, o.normal, o.color, o.material, o.params, o.anchor, o.dissolve, o.thin, o.gives_way, o.glow,
        raw.occlusion_sway,
    );
}
@vertex fn vs_layered_depth(raw: TexturedIn) -> MeshOut {
    return mesh_out(layered_in(raw));
}
@vertex fn vs_layered_shadow(raw: TexturedIn) -> @builtin(position) vec4<f32> {
    return view.view_proj * vec4<f32>(mesh_world(layered_in(raw)), 1.0);
}

// The way across a blade card from this vertex to the one opposite it, mesh space (static_mesh.rs
// `with_blade_partners`: the fraction of the pattern code), zero where it is not known; w: 1 if
// that way is in the first half turn about +Y, else -1 (opposite for the opposite vertex).
const ACROSS_TURNS: u32 = 128u;
const ACROSS_LENGTHS: u32 = 128u;
const ACROSS_STEP: f32 = 0.0005;
fn blade_across(params: vec3<f32>) -> vec4<f32> {
    if (params.z <= 1.5) {
        return vec4<f32>(0.0);
    }
    let code = u32(clamp((params.z - 2.0) * f32(ACROSS_TURNS * ACROSS_LENGTHS), 0.0, f32(ACROSS_TURNS * ACROSS_LENGTHS - 1u)));
    let q = code / ACROSS_LENGTHS;
    let turn = f32(q) / f32(ACROSS_TURNS) * 6.2831853;
    let half_turn = select(-1.0, 1.0, q < ACROSS_TURNS / 2u);
    return vec4<f32>(vec3<f32>(cos(turn), 0.0, sin(turn)) * (f32(code % ACROSS_LENGTHS) * ACROSS_STEP), half_turn);
}

// The narrowest a blade card is drawn, in pixels across the picture.
const BLADE_PIXELS: f32 = 1.5;
// Seen edge-on a blade still shows this share of its width (it is curved and has some body).
const BLADE_EDGE_ON: f32 = 0.3;

// A blade card thinner on screen than `BLADE_PIXELS` (far off, or seen edge-on) is drawn that
// wide, its two edges pushed apart across the view, and fainter by as much (`thin`): a blade
// thinner than a pixel would otherwise fall between the multisamples and come and go in dashes
// along its length as the camera moves, the tuft seeming to shake (as blades.wgsl keeps ground
// cover). x, y, z: where the vertex goes; w: how much fainter the blade is drawn, 0..1.
fn widen_blade(world: vec3<f32>, across: vec3<f32>, half_turn: f32) -> vec4<f32> {
    let width = length(across);
    if (width <= 0.0 || baking() != 0u) {
        return vec4<f32>(world, 0.0);
    }
    let middle = world + across * 0.5;
    let to_eye = view.eye.xyz - middle;
    let depth = max(view_depth(middle), 0.05);
    let pixel = depth * 2.0 * view.viewport.w / view.viewport.y;
    // Across the view, level: blades stand up, so that is across them on screen.
    let side = normalize(cross(vec3<f32>(0.0, 1.0, 0.0), to_eye) + vec3<f32>(1e-6, 0.0, 0.0));
    let seen = dot(across, side);
    let shown = max(abs(seen), BLADE_EDGE_ON * width);
    let drawn = max(shown, BLADE_PIXELS * pixel);
    // Away from the opposite vertex; edge-on, by which of the two it is.
    let away = select(-sign(seen), half_turn, abs(seen) < 1e-3 * width);
    return vec4<f32>(world + side * (away * 0.5 * (drawn - abs(seen))), 1.0 - shown / drawn);
}

fn mesh_out(v: MeshVertex) -> MeshOut {
    var world = mesh_world(v);
    var out: MeshOut;
    let across = blade_across(v.params);
    if (across.w != 0.0) {
        let widened = widen_blade(world, mat3x3<f32>(v.m0.xyz, v.m1.xyz, v.m2.xyz) * across.xyz, across.w);
        world = widened.xyz;
        out.thin = widened.w;
    }
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    // Under a uniform scale, normals turn with the rotation part; normalising removes the scale.
    out.normal = normalize(mat3x3<f32>(v.m0.xyz, v.m1.xyz, v.m2.xyz) * v.normal);
    out.color = v.color * v.tint.rgb;
    out.material = vec2<f32>(clamp(v.tint.a, 0.0, 1.0), v.occlusion_sway.x);
    out.params = v.params;
    out.anchor = v.m3.xyz;
    out.dissolve = v.m0.w;
    out.gives_way = v.m1.w;
    out.glow = v.m2.w;
    return out;
}

struct RigidIn {
    @location(0) position: vec3<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
};

fn rigid_position(v: RigidIn) -> vec4<f32> {
    let world = (mat4x4<f32>(v.m0, v.m1, v.m2, v.m3) * vec4<f32>(v.position, 1.0)).xyz;
    return view.view_proj * vec4<f32>(world, 1.0);
}

// Match MeshOut for the ground's equal-depth test, and vs_mesh_shadow for shadow maps.
@vertex fn vs_rigid_depth(v: RigidIn) -> @builtin(position) @invariant vec4<f32> {
    return rigid_position(v);
}
@vertex fn vs_rigid_shadow(v: RigidIn) -> @builtin(position) vec4<f32> {
    return rigid_position(v);
}

@vertex
fn vs_mesh_shadow(raw: MeshIn) -> @builtin(position) vec4<f32> {
    return view.view_proj * vec4<f32>(mesh_world(mesh_in(raw)), 1.0);
}

// Gloss 0..1 as roughness 1..0.25.
fn gloss_roughness(gloss: f32) -> f32 {
    return 1.0 - 0.75 * gloss;
}

fn base_surface(base: vec3<f32>, n: vec3<f32>, geometric: vec3<f32>, roughness: f32, occlusion: f32) -> Surface {
    var s: Surface;
    s.base = base;
    s.n = n;
    s.geometric = geometric;
    s.strand = vec3<f32>(0.0, 1.0, 0.0);
    s.roughness = roughness;
    s.metalness = 0.0;
    s.subsurface = 0.0;
    s.sheen = 0.0;
    s.anisotropy = 0.0;
    s.occlusion = occlusion;
    s.emissive = vec3<f32>(0.0);
    s.rim = 0.0;
    return s;
}

fn view_depth(world: vec3<f32>) -> f32 {
    return -(view.view * vec4<f32>(world, 1.0)).z;
}

// Sun, sky, shadows, occlusion and fog for an opaque surface.
fn finish(s: Surface, world: vec3<f32>, pixel: vec2<f32>) -> vec4<f32> {
    return finish_weathered(s, world, pixel, 0.8, 1.0);
}

// `finish`, with the weather on it: how `porous` the surface is to rain and how much snow it
// `holds` (common.wgsl `weathered`).
fn finish_weathered(surface: Surface, world: vec3<f32>, pixel: vec2<f32>, porous: f32, holds: f32) -> vec4<f32> {
    if (baking() != 0u) {
        return bake_output(surface, world, 0.0);
    }
    let s = weathered(surface, world, porous, holds);
    let depth = view_depth(world);
    let hidden = surface_occlusion(pixel, depth);
    let ao = hidden.x;
    let shadow = sun_shadow(world, s.geometric, depth) * hidden.y;
    return encode_hdr(apply_fog(shade_surface(s, world, ao, shadow), world));
}

// A normal tilted by a height field's world gradient `g` (metres of height per metre), keeping
// only the part of `g` along the surface (Mikkelsen's surface gradient).
fn perturb(n: vec3<f32>, g: vec3<f32>) -> vec3<f32> {
    return normalize(n - (g - n * dot(n, g)));
}

// ---- giving way ----------------------------------------------------------------------------

// How much of an instance that gives way to the picture's subject (`MeshInstance::giving_way`: a
// trunk, a pole, a prop) is dissolved at `world`, in the camera's view: `GIVES_WAY_MOST` of it
// within `GIVES_WAY_CORE` of the clearing's radius of the line from the eye to the subject
// (`Clearing`), none from the radius on, and none from `GIVES_WAY_BEFORE` metres before the
// subject on: what stands beside or behind the subject hides nothing of it. A faint screen of it
// stays (`GIVES_WAY_MOST` is short of all), so what gave way is still seen to stand there. No
// other view has a clearing (a shadow's, a bake's: they draw it whole).
const GIVES_WAY_MOST: f32 = 0.85;
const GIVES_WAY_CORE: f32 = 0.55;
const GIVES_WAY_BEFORE: vec2<f32> = vec2<f32>(1.1, 0.5);
fn in_the_way(world: vec3<f32>) -> f32 {
    let radius = scene.clearing.w;
    if (radius <= 0.0 || baking() != 0u) {
        return 0.0;
    }
    let eye = view.eye.xyz;
    let line = scene.clearing.xyz - eye;
    let reach = max(length(line), 1e-3);
    let along = dot(world - eye, line) / reach;
    let off = distance(world, eye + line * (clamp(along, 0.0, reach) / reach));
    let before = 1.0 - smoothstep(reach - GIVES_WAY_BEFORE.x, reach - GIVES_WAY_BEFORE.y, along);
    return GIVES_WAY_MOST * (1.0 - smoothstep(radius * GIVES_WAY_CORE, radius, off)) * before;
}

// Whether a mesh's fragment is left out: its instance's dissolved share
// (`MeshInstance::dissolved`), and what of it gives way to the subject (`in_the_way`), through
// the one ordered dither.
fn mesh_gone(in: MeshOut) -> bool {
    if (SOLID) {
        return false;
    }
    return dissolved(in.clip.xy, max(in.dissolve, in.gives_way * in_the_way(in.world)));
}

// ---- plain ----------------------------------------------------------------------------------

@fragment
fn fs_mesh(in: MeshOut) -> @location(0) vec4<f32> {
    if (mesh_gone(in)) {
        discard;
    }
    let n = normalize(in.normal);
    let footprint = max(length(fwidth(in.world)) * output_pixel(), 1e-4);
    let roughness = specular_aa(n, gloss_roughness(in.material.x));
    let grain = surface_grain(in.world - in.anchor, n, roughness, footprint, 1.0);
    let s = base_surface(in.color * grain.tone, grain.n, n, grain.roughness, in.material.y);
    return finish(s, in.world, in.clip.xy);
}

// With no weather, shadows, AO or fog, those operations are identities. Keeping this
// entry separate lets the backend remove their samplers and inactive shader machinery.
@fragment
fn fs_mesh_clear(in: MeshOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let roughness = specular_aa(n, gloss_roughness(in.material.x));
    let surface = base_surface(in.color, n, n, roughness, in.material.y);
    return encode_hdr(shade_surface(surface, in.world, 1.0, 1.0));
}

@fragment
fn fs_mesh_prepass(in: MeshOut) -> @location(0) vec4<f32> {
    if (mesh_gone(in)) {
        discard;
    }
    return prepass_output(normalize(in.normal), in.world);
}

// ---- built ----------------------------------------------------------------------------------

// A building's face (`BuiltVertex` in static_mesh.rs): where the point is on its face, its
// distances to the face's edges, and the face's dressing, the same for every vertex of it.
// Decoded by `built_in`.
struct BuiltVertex {
    position: vec3<f32>,
    normal: vec3<f32>,
    color: vec3<f32>,
    // u, rise, the face's height (the same for every vertex of it)
    frame: vec3<f32>,
    // to the face's ends along u: at -t, +t
    ends: vec2<f32>,
    // unit, emissive, ground
    surface: vec3<f32>,
    // dressing, seed, light (occlusion, sky in 16 bits each)
    codes: vec3<u32>,
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    m3: vec4<f32>,
    tint: vec4<f32>,
};

struct BuiltOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    // u, rise; to the face's ends along u: at -t, +t
    @location(3) frame: vec4<f32>,
    // The face's height: flat, as everything a layout is fitted to (dress.wgsl `Face::size`).
    @location(4) @interpolate(flat) height: f32,
    // x: wear 0..1 (the instance's gloss channel); y: the ground's height (moved with the
    // instance); z: unit; w: emissive
    @location(5) @interpolate(flat) surface: vec4<f32>,
    @location(6) @interpolate(flat) codes: vec2<u32>,
    // the baked occlusion and sky
    @location(7) light: vec2<f32>,
    // The share of it dissolved, and whether it gives way to the subject (the transform's w row:
    // `MeshInstance::dissolved`, `MeshInstance::giving_way`).
    @location(8) @interpolate(flat) leaves: vec2<f32>,
    // Where it is in its mesh's own frame, metres: what it dissolves by (`built_left`).
    @location(9) own: vec3<f32>,
};

@vertex
fn vs_built(raw: BuiltIn) -> BuiltOut {
    let v = built_in(raw);
    let m = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    var out: BuiltOut;
    let world = (m * vec4<f32>(v.position, 1.0)).xyz;
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.normal = normalize(mat3x3<f32>(v.m0.xyz, v.m1.xyz, v.m2.xyz) * v.normal);
    out.color = v.color * v.tint.rgb;
    out.frame = vec4<f32>(v.frame.xy, v.ends);
    out.height = v.frame.z;
    out.surface = vec4<f32>(clamp(v.tint.a, 0.0, 1.0), v.surface.z + v.m3.y, v.surface.x, v.surface.y);
    out.codes = v.codes.xy;
    out.light = vec2<f32>(f32(v.codes.z & 65535u), f32(v.codes.z >> 16u)) / 65535.0;
    out.leaves = vec2<f32>(v.m0.w, v.m1.w);
    out.own = v.position;
    return out;
}

@vertex
fn vs_built_shadow(v: BuiltIn) -> @builtin(position) vec4<f32> {
    // (Its position is f32 in either format.)
    let m = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    return view.view_proj * (m * vec4<f32>(v.position, 1.0));
}

// A built vertex's part in the handover (`handed_over`; static_mesh.rs `BuiltVertex::near`,
// `stand_in`): 0 none, 1 drawn near, 2 a stand-in.
fn built_handover(dressing: u32) -> u32 {
    return select(select(0u, 2u, ((dressing >> 26u) & 1u) == 1u), 1u, ((dressing >> 25u) & 1u) == 1u);
}

// A building's mesh dissolves in patches of its own frame, which move with it: as ink leaves paper.
// How large the patches are and how ragged their edges, metres; and how much of what shows, along
// those edges, is inked, down to which share of its colour.
const PATCH: f32 = 0.055;
const PATCH_RAGGED: f32 = 0.017;
const PATCH_EDGE: f32 = 0.09;
const PATCH_INK: f32 = 0.12;
// Its noise's spread as an even one, 0..1 (a logistic curve of the noise's own deviation), so that
// the share dissolved is the share left out.
const PATCH_EVEN: f32 = 6.4;

// How far a built fragment is from being left out by its instance's dissolved share: below 0 it is
// gone, just above it lies along an edge of what is left. Patches too small to see on the picture
// give way to the ordered dither every mesh dissolves through.
fn built_left(in: BuiltOut) -> f32 {
    if (in.leaves.x <= 0.0) {
        return 1.0;
    }
    let pixel = 2.0 * view.viewport.w * view_depth(in.world) / view.viewport.y;
    let coarse = cloud_noise3(in.own / PATCH);
    let ragged = cloud_noise3(in.own / PATCH_RAGGED + 17.0);
    let even = 1.0 / (1.0 + exp(-PATCH_EVEN * (0.7 * coarse + 0.3 * ragged)));
    return mix(even, ordered_dither(in.clip.xy), smoothstep(0.2, 0.5, pixel / PATCH)) - in.leaves.x;
}

// Whether a built fragment is left out: its instance's dissolved share, what of it gives way to the
// subject (through the ordered dither, as every mesh does: it is looked through, not gone), or handed over.
fn built_gone(in: BuiltOut) -> bool {
    if (SOLID) {
        return false;
    }
    if (in.leaves.y > 0.0 && dissolved(in.clip.xy, in_the_way(in.world))) {
        return true;
    }
    return built_left(in) < 0.0 || handed_over(in.clip.xy, in.world, built_handover(in.codes.x));
}

@fragment
fn fs_built_prepass(in: BuiltOut) -> @location(0) vec4<f32> {
    if (built_gone(in)) {
        discard;
    }
    return prepass_output(normalize(in.normal), in.world);
}

@fragment
fn fs_built(in: BuiltOut) -> @location(0) vec4<f32> {
    if (built_gone(in)) {
        discard;
    }
    var b = built_surface(in);
    if (!SOLID && in.leaves.x > 0.0) {
        // (Inked as it starts to go, not at once.)
        let inked = smoothstep(0.0, PATCH_EDGE, in.leaves.x) * (1.0 - smoothstep(0.0, PATCH_EDGE, built_left(in)));
        b.surface.base *= mix(1.0, PATCH_INK, inked);
    }
    return finish_weathered(b.surface, in.world, in.clip.xy, 0.8 * b.weathers, b.weathers);
}

// A building's surface before the light, and whether rain and snow lie on it (1) or not (0: it
// glows, a lamp or a lit screen). Its dressing and weathering are laid out from `in.world` and
// `in.normal` (a shattered piece's are where it was at rest: static_mesh/shatter.wgsl).
struct BuiltSurface {
    surface: Surface,
    weathers: f32,
};

fn built_surface(in: BuiltOut) -> BuiltSurface {
    let geometric = normalize(in.normal);
    let fw = fwidth(in.world);
    let footprint = max(max(fw.x, fw.y), fw.z) * output_pixel() + 1e-5;
    let dressing = in.codes.x;
    let pattern = dressing & 255u;
    let rough = f32((dressing >> 8u) & 255u) / 255.0;
    let entry = weatherings.entries[(dressing >> 16u) & 255u];
    let along_t = ((dressing >> 24u) & 1u) == 1u;
    let unit = max(in.surface.z, 0.02);
    let age = aging(entry, in.surface.x, in.codes.y);
    let f = mesh_face(geometric, in.frame.x, in.frame.y, in.height, in.world, along_t);
    // Up to its highest edge and down to its lowest: neither where it runs on round.
    let round = in.height >= FACE_ROUND;
    let top = select(in.height - in.frame.y, FAR_EDGE, round);
    let foot = select(in.frame.y, FAR_EDGE, round);
    var d: Dressing;
    d.tone = vec3<f32>(1.0);
    d.tilt = vec2<f32>(0.0);
    d.occlusion = 1.0;
    d.roughness = 0.0;
    d.glow = 1.0;
    d.bevel = 1.0;
    if (pattern >= PATTERN_DRESSED_FIRST && pattern <= PATTERN_DRESSED_LAST) {
        d = dress(pattern, f, unit, age.wear, footprint, in.world);
    }
    // `b` runs down the face: its lowest edge is at +b, its highest at -b.
    let a = arris(f, vec4<f32>(in.frame.zw, top, foot), age.wear, entry.a.y, d.bevel, footprint);
    var n = arris_normal(f, a, d.tilt);
    let w = weather(entry, age, in.color * d.tone, f, geometric, in.world, in.world.y - in.surface.y, a.z, top, footprint);
    n = normalize(n + w.lean);
    // (Its dressing has its own relief: only how worn it is differs from place to place.)
    let grain = surface_grain(in.world, n, clamp(rough + d.roughness + w.roughness, 0.04, 1.0), footprint, 0.0);
    let roughness = grain.roughness;
    let decal = decals_on(w.base * grain.tone, roughness, n, geometric, in.world, footprint);
    let baked = in.light.x * sky_occlusion(in.light.y, in.world, geometric);
    var s = base_surface(decal.base, decal.n, geometric, specular_aa(decal.n, decal.roughness), d.occlusion * w.occlusion * decal.occlusion * baked);
    s.emissive = glow_now(in.color, in.surface.w, ((dressing >> 27u) & 1u) == 1u) * d.glow + decal.emit;
    // Rain and snow on it, unless it glows (a lamp, a lit screen).
    return BuiltSurface(s, select(1.0, 0.0, in.surface.w >= 1.0));
}

// ---- ground ---------------------------------------------------------------------------------

// The ground with what the last rain left on it (`scene.ground_water`): puddles standing where it is
// flat, in its hollows and its own pits and joints first, mirroring what is round them; damp and
// dark about them. Turf drinks it. (The Flat path has nothing to mirror in them: its ground is dry.)
fn standing_water(s_in: Surface, world: vec3<f32>) -> Surface {
    var s = s_in;
    let level_ground = smoothstep(0.984, 0.998, s.geometric.y) * (1.0 - smoothstep(0.08, 0.3, s.sheen));
    if (FLAT || scene.ground_water.x <= 0.0 || level_ground <= 0.0) {
        return s;
    }
    let hollow = fbm(world.xz * 0.19 + vec2<f32>(12.7, 4.1), 2) + 0.4 * fbm(world.xz * 0.8 + vec2<f32>(3.9, 8.6), 3)
        + 0.3 * (1.0 - s.occlusion);
    let shore = mix(0.7, 0.05, scene.ground_water.x);
    let pool = smoothstep(shore, shore + 0.035, hollow) * level_ground;
    let damp = smoothstep(shore - 0.3, shore, hollow) * level_ground;
    s.base = s.base * (1.0 - 0.42 * damp) * (1.0 - 0.4 * pool);
    s.roughness = mix(s.roughness * (1.0 - 0.4 * damp), 0.05, pool);
    s.occlusion = mix(s.occlusion, 1.0, 0.8 * pool);
    s.n = normalize(mix(s.n, s.geometric, pool));
    return s;
}

// One layer of ground: its colour multiplier, relief (0..1, for blending), the world gradient of
// its bump, roughness, cavity occlusion and sheen (grass).
struct Layer {
    tone: vec3<f32>,
    height: f32,
    gradient: vec3<f32>,
    roughness: f32,
    cavity: f32,
    sheen: f32,
};

// How far across the ground's rock breaks into blocks, metres.
const ROCK_BLOCK: f32 = 1.8;

// Bare rock: the rock every surface is drawn with (dress.wgsl `rock`: blocks a metre or two
// across with cracks between them, grain and crystals down to the pixel, lichen on what faces
// up), seen along each axis. Over it, at the scale of the land: sedimentary beds a few metres
// thick, gently warped and tilted, each its own shade, their edges standing out as ledges on
// steep faces; dark streaks down the fall line where water runs; warm and cool stone over tens
// of metres.
fn rock_layer(p: vec3<f32>, n: vec3<f32>, footprint: f32) -> Layer {
    let rock = dress_world(PATTERN_ROCK, p, n, ROCK_BLOCK, 0.5, footprint);

    // Beds: `s` counts them upwards; they vary in thickness and break off along their length.
    let thickness = 2.6;
    let tilt = vec2<f32>(0.07, -0.045);
    let warp = fbm(p.xz * 0.012 + vec2<f32>(7.1, 2.3), 2) * 5.0 + fbm_seen(p.xz * 0.05 + vec2<f32>(1.9, 8.2), 2, footprint * 0.05) * 1.2;
    let s0 = (p.y + dot(p.xz, tilt) + warp) / thickness;
    let s = s0 + 0.32 * sin(s0 * 1.7 + 1.3);
    let ds = (1.0 + 0.32 * 1.7 * cos(s0 * 1.7 + 1.3)) / thickness;
    let bed = floor(s);
    let f = s - bed;
    let visible = clamp(1.6 - footprint / thickness * 5.0, 0.0, 1.0);
    let bed_hash = hash2(vec2<i32>(i32(bed), 17));
    let next_hash = hash2(vec2<i32>(i32(bed) + 1, 17));
    let bed_shade = mix(bed_hash, next_hash, smoothstep(0.6, 1.0, f));
    let bed_tone = mix(1.0, 0.84 + 0.3 * bed_shade, clamp(1.6 - footprint / thickness * 1.5, 0.0, 1.0));
    // Where a bed stands proud, its face juts out at the top and recedes below: a lit lip, a
    // shaded undercut.
    let proud = smoothstep(0.1, 0.5, noise(vec2<f32>(dot(p.xz, vec2<f32>(0.045, 0.03)), bed * 0.71)) * 0.5 + bed_hash * 0.5) * visible;
    // (The face's outward reach rises over the lower part of the bed: d(reach)/d(bed).)
    let rise = 1.0 - smoothstep(0.0, 0.45, f);
    let ledge_grad = vec3<f32>(tilt.x, 1.0, tilt.y) * (0.9 * rise * rise * ds * thickness * proud);
    let undercut = 1.0 - 0.2 * proud * rise * rise;

    // Gullies down the fall line: coordinates along the contour and up the slope.
    let flat_n = n.xz;
    let steep = length(flat_n);
    let across = vec2<f32>(-flat_n.y, flat_n.x) / max(steep, 1e-3);
    let along = dot(p.xz, across);
    let streak = fbm_seen(vec2<f32>(along * 0.22, p.y * 0.03), 3, footprint * 0.22);
    let wet = smoothstep(0.0, 0.5, streak) * smoothstep(0.3, 0.8, steep);

    // Warm and cool stone.
    let hue = fbm(p.xz * 0.021 + vec2<f32>(p.y * 0.013, 4.4), 2);
    let tint = mix(vec3<f32>(0.95, 0.97, 1.0), vec3<f32>(1.09, 1.0, 0.87), smoothstep(-0.35, 0.35, hue));

    var out: Layer;
    // Raised faces catch light and dust, hollows are darker.
    let h = rock.height;
    out.tone = rock.tone * (0.85 + 0.3 * h) * bed_tone * undercut * (1.0 - 0.32 * wet) * tint;
    out.height = h;
    out.gradient = ledge_grad - rock.lean;
    out.roughness = 0.82 + rock.roughness - 0.1 * h - 0.1 * wet;
    out.cavity = rock.occlusion * mix(0.7, 1.0, smoothstep(0.1, 0.55, h)) * undercut;
    out.sheen = 0.0;
    return out;
}

// How far across the ground's paving flags are, metres.
const PAVING_FLAG: f32 = 0.9;

// Paving: dressed flagstones (dress.wgsl `flagstones`: hand-cut flags `PAVING_FLAG` across in
// staggered rows, some split, each its own tone, their edges worn round into dark joints, grit and
// crystals up close), seen along each axis. Over them granite's own grain, in tone and relief,
// and the wear of a public square: grime gathered along the joints, a granular speckle that holds
// at a few metres, and broad stains over metres, damp darker and trodden paler. The joints stand lowest, so where paving meets earth or turf the
// soil fills them first.
fn paving_layer(p: vec3<f32>, n: vec3<f32>, footprint: f32) -> Layer {
    let flags = dress_world(PATTERN_FLAGSTONES, p, n, PAVING_FLAG, 0.5, footprint);
    let near_joint = 1.0 - smoothstep(0.6, 0.97, flags.occlusion);
    let speckle = fbm_d(p.xz * 9.0 + vec2<f32>(3.1, 7.7), 3, footprint * 9.0).x;
    let grain = fbm_d(p.xz * 34.0 + vec2<f32>(8.3, 0.6), 3, footprint * 34.0);
    let stain = fbm_seen(p.xz * 0.23 + vec2<f32>(6.2, 1.4), 3, footprint * 0.23);
    let trodden = fbm_seen(p.xz * 0.11 + vec2<f32>(2.7, 9.3), 2, footprint * 0.11);
    var out: Layer;
    out.tone = flags.tone * (1.0 - 0.14 * near_joint) * (1.0 + 0.07 * speckle + 0.12 * grain.x)
        * (1.0 - 0.2 * smoothstep(0.0, 0.5, stain)) * (1.0 + 0.08 * smoothstep(0.0, 0.45, trodden));
    out.height = 0.2 + 0.65 * smoothstep(0.5, 0.95, flags.occlusion);
    out.gradient = -flags.lean + vec3<f32>(grain.y, 0.0, grain.z) * 34.0 * 0.0012 * (1.0 - near_joint);
    // Polished by feet, most where most of them go; the joints and what gathers along them stay dull.
    // (Not on the Flat path: no shadow keeps the sun from glinting off it through a building.)
    let polish = select(0.24 + 0.16 * smoothstep(-0.2, 0.4, trodden) - 0.14 * smoothstep(0.0, 0.4, stain), 0.0, FLAT);
    out.roughness = 0.82 - polish * (1.0 - near_joint) + flags.roughness + 0.1 * grain.x + 0.06 * speckle;
    out.cavity = flags.occlusion;
    out.sheen = 0.0;
    return out;
}

// Bare soil: crumbs and clods of earth swelling over a hand, drier and paler on their crowns, damp
// and dark between; grit through all of it, pebbles in drifts, here and there a stone. Broad patches
// of it run from ochre to umber. On a face's plane `q` (metres); `gradient.xy` is the bump's gradient
// along that plane.
fn soil_on(q: vec2<f32>, footprint: f32) -> Layer {
    let earth = fbm_d(q * 1.9, 4, footprint * 1.9);
    let crumb = fbm_d(q * 13.0 + vec2<f32>(3.3, 7.9), 3, footprint * 13.0);
    let damp = fbm_seen(q * 0.15 + vec2<f32>(4.0, 9.0), 2, footprint * 0.15);
    let hue = fbm_seen(q * 0.33 + vec2<f32>(7.4, 2.2), 3, footprint * 0.33);
    let drift = smoothstep(-0.35, 0.5, noise(q * 0.4 + vec2<f32>(2.1, 6.4)));
    let grit = stones_on(q, 32.0, 0.2 + 0.5 * drift, 0.34, 0.35, 0.0, footprint);
    let pebbles = stones_on(q + vec2<f32>(0.53, 0.19), 12.0, 0.05 + 0.25 * drift, 0.31, 0.5, 0.15, footprint);
    let stones = stones_on(q + vec2<f32>(0.37, 0.71), 4.6, 0.02 + 0.07 * drift, 0.3, 0.5, 0.25, footprint);
    var out: Layer;
    let crown = 0.5 + 0.55 * earth.x + 0.45 * crumb.x;
    out.tone = vec3<f32>(mix(0.66, 1.12, clamp(crown, 0.0, 1.0)))
        * mix(vec3<f32>(0.92, 0.93, 0.97), vec3<f32>(1.1, 1.0, 0.86), smoothstep(-0.3, 0.3, hue))
        * mix(vec3<f32>(1.0), vec3<f32>(0.72, 0.71, 0.73), smoothstep(0.0, 0.45, damp))
        * grit.tone * pebbles.tone * stones.tone;
    out.height = clamp(0.33 + 0.3 * earth.x + 0.2 * grit.height + 0.35 * pebbles.height + 0.5 * stones.height, 0.0, 1.0);
    out.gradient = vec3<f32>(
        earth.yz * 1.9 * 0.034 + crumb.yz * 13.0 * 0.006 + grit.gradient + pebbles.gradient + stones.gradient, 0.0);
    out.roughness = 0.92 - 0.12 * smoothstep(0.0, 0.45, damp) - 0.18 * max(pebbles.height, stones.height);
    // Stones sit in a little hollow of their own shade.
    out.cavity = (1.0 - 0.14 * grit.rim) * (1.0 - 0.28 * pebbles.rim) * (1.0 - 0.35 * stones.rim)
        * mix(0.72, 1.0, smoothstep(0.15, 0.6, crown));
    out.sheen = 0.0;
    return out;
}

// Stones bedded in earth (`earth_on`'s): in a cell `1 / scale` metres across, one stone where
// the cell's id is under `crowd`, its radius `size` of the cell (each its own, ±35%; under half
// a cell, for `stone_near`), its crown standing `relief` of its radius proud of the earth, lumpy
// by `lumpy` (a warp, in cells). Pale and grey granite, some warm with iron. Stones narrower than
// a pixel or two settle into what they come to together (`footprint`: a pixel, metres), so the
// gravel never sparkles.
struct Stones {
    tone: vec3<f32>,
    // 0..1 over the crown.
    height: f32,
    // Its bump's gradient along the plane, metres per metre (rising towards its middle).
    gradient: vec2<f32>,
    // The earth pressed up round its foot, in its shade (0..1).
    rim: f32,
};

// The stones' mean shade, and the share of the ground a stone of `size` covers on average
// (π r², its radius varied as `stones_on` varies it).
const STONE_SHADE: vec3<f32> = vec3<f32>(1.2, 1.17, 1.13);
const STONE_COVER: f32 = 3.27;

// The stone nearest `p` (in cells) among the 2×2 cells round it, one in each cell whose id is
// under `crowd`, its centre in the middle eight tenths of the cell (as `cells` lays them out):
// every stone of a radius under half a cell that covers `p` is among them, for under half the
// cost of `cells`. None: an id of 2.
fn stone_near(p: vec2<f32>, crowd: f32) -> Cell {
    let base = vec2<i32>(floor(p - 0.5));
    var out: Cell;
    out.offset = vec2<f32>(8.0);
    out.border = 0.0;
    out.id = 2.0;
    var nearest = 64.0;
    for (var j = 0; j < 2; j = j + 1) {
        for (var i = 0; i < 2; i = i + 1) {
            let k = base + vec2<i32>(i, j);
            let id = hash2(k + vec2<i32>(13, 71));
            if (id < crowd) {
                let o = vec2<f32>(k) + vec2<f32>(hash2(k), hash2(k + vec2<i32>(91, 37))) * 0.8 + 0.1 - p;
                let d = dot(o, o);
                if (d < nearest) {
                    nearest = d;
                    out.offset = o;
                    out.id = id;
                }
            }
        }
    }
    return out;
}

fn stones_on(q: vec2<f32>, scale: f32, crowd: f32, size: f32, relief: f32, lumpy: f32, footprint: f32) -> Stones {
    var s: Stones;
    // What they come to where none can be made out: their shade over the share they cover.
    let average = vec3<f32>(1.0) + (STONE_SHADE - vec3<f32>(1.0)) * min(STONE_COVER * size * size * crowd, 1.0);
    s.tone = average;
    s.height = 0.0;
    s.gradient = vec2<f32>(0.0);
    s.rim = 0.0;
    let fade = smoothstep(0.6, 1.8, 2.0 * size / (scale * footprint));
    if (fade <= 0.0 || crowd <= 0.0) {
        return s;
    }
    var p = q * scale;
    if (lumpy > 0.0) {
        p = p + vec2<f32>(noise(p * 0.6), noise(p * 0.6 + vec2<f32>(5.2, 1.3))) * lumpy;
    }
    let c = stone_near(p, crowd);
    let here = step(c.id, crowd) * fade;
    // The ids under `crowd`, spread over 0..1 again: each stone's own size and shade.
    let k = c.id / crowd;
    let r0 = size * (0.65 + 0.7 * fract(k * 13.1));
    let r = length(c.offset) / r0;
    // A smooth crown, (1 - r²)²: no lip at its edge to catch the light.
    let cap = clamp(1.0 - r * r, 0.0, 1.0);
    s.height = cap * cap * here;
    // d(height)/dq for a crown `relief * r0 / scale` metres high.
    s.gradient = c.offset * (4.0 * relief * cap / r0) * here;
    let shade = 0.9 + 0.6 * fract(k * 7.31);
    let colour = vec3<f32>(shade) * mix(vec3<f32>(0.96, 0.99, 1.05), vec3<f32>(1.04, 0.96, 0.84), fract(k * 3.77));
    s.tone = mix(average, mix(vec3<f32>(1.0), colour, (1.0 - smoothstep(0.8, 1.0, r)) * step(c.id, crowd)), fade);
    s.rim = smoothstep(0.9, 1.05, r) * (1.0 - smoothstep(1.05, 1.3, r)) * here;
    return s;
}

// Packed earth: fine gravel trodden into earth, as a castle's courtyard, a barrier's yard or a
// track is. Grit and stones a centimetre to a few across packed close, thicker in drifts and
// thinner where the earth shows; here and there one the size of an egg; the earth between
// swelling a little over a hand, blotched over a span, mottled over a few metres, damp patches
// darker. `wear` (0..1) is how much it is walked: the loose stones pressed in or kicked aside,
// its face smoother and a little less rough. On a face's plane `q` (metres), as `soil_on`.
fn earth_on(q: vec2<f32>, footprint: f32, wear: f32) -> Layer {
    let loose = 1.0 - wear;
    let body = fbm_d(q * 2.6, 3, footprint * 2.6);
    let blotch = fbm_d(q * 5.0 + vec2<f32>(2.9, 4.4), 3, footprint * 5.0).x;
    let grain = fbm_d(q * 45.0 + vec2<f32>(6.3, 0.8), 2, footprint * 45.0).x;
    let mottle = fbm_seen(q * 0.6 + vec2<f32>(3.7, 1.2), 2, footprint * 0.6);
    let damp = fbm_seen(q * 0.16 + vec2<f32>(8.0, 2.5), 2, footprint * 0.16);
    let drift = smoothstep(-0.45, 0.45, noise(q * 0.5 + vec2<f32>(1.7, 6.1)));
    let fine = stones_on(q, 30.0, (0.4 + 0.4 * drift) * (0.5 + 0.5 * loose), 0.34, 0.2 + 0.2 * loose, 0.0, footprint);
    let mid = stones_on(q + vec2<f32>(0.53, 0.19), 16.0, (0.12 + 0.18 * drift) * (0.25 + 0.75 * loose), 0.3, 0.35, 0.0, footprint);
    let coarse = stones_on(q + vec2<f32>(0.37, 0.71), 9.0, (0.03 + 0.06 * drift) * (0.2 + 0.8 * loose), 0.27, 0.45, 0.3, footprint);
    var out: Layer;
    out.tone = vec3<f32>(1.0 + 0.2 * mottle + 0.06 * body.x + 0.12 * blotch + 0.1 * grain)
        * mix(vec3<f32>(1.0), vec3<f32>(0.84, 0.85, 0.88), smoothstep(0.05, 0.5, damp))
        * fine.tone * mid.tone * coarse.tone;
    out.height = clamp(0.38 + 0.18 * body.x + 0.25 * fine.height + 0.35 * mid.height + 0.45 * coarse.height, 0.0, 1.0);
    out.gradient = vec3<f32>(body.yz * 2.6 * 0.025 * (0.4 + 0.6 * loose) + fine.gradient + mid.gradient + coarse.gradient, 0.0);
    out.roughness = 0.93 - 0.08 * wear;
    out.cavity = (1.0 - 0.12 * fine.rim) * (1.0 - 0.15 * mid.rim) * (1.0 - 0.2 * coarse.rim);
    out.sheen = 0.0;
    return out;
}

// Turf: clumps and the shade between them; patches over a few metres fresher or drier. On a
// face's plane `q`, as `soil_on`.
fn grass_on(q: vec2<f32>, footprint: f32) -> Layer {
    let clumps = fbm_d(q * 1.6, 4, footprint * 1.6);
    let fine = fbm_d(q * 7.0 + vec2<f32>(4.1, 9.7), 3, footprint * 7.0);
    var out: Layer;
    let v = clamp(0.5 + 0.6 * clumps.x + 0.25 * fine.x, 0.0, 1.0);
    let field = fbm_seen(q * 0.08 + vec2<f32>(11.0, 3.0), 3, footprint * 0.08);
    let dry = smoothstep(0.1, 0.55, field);
    let lush = smoothstep(-0.05, -0.5, field);
    var tone = mix(vec3<f32>(0.7, 0.73, 0.7), vec3<f32>(1.1, 1.08, 0.97), v);
    tone = tone * mix(vec3<f32>(1.0), vec3<f32>(1.16, 1.05, 0.8), dry * 0.55);
    tone = tone * mix(vec3<f32>(1.0), vec3<f32>(0.86, 1.0, 0.9), lush * 0.6);
    out.tone = tone;
    out.height = clamp(0.45 + 0.3 * clumps.x, 0.0, 1.0);
    out.gradient = vec3<f32>(clumps.yz * 1.6 * 0.035 + fine.yz * 7.0 * 0.005, 0.0);
    out.roughness = 0.95;
    out.cavity = mix(0.7, 1.0, v);
    out.sheen = 0.6;
    return out;
}

const LAYER_SOIL: i32 = 0;
const LAYER_GRASS: i32 = 1;
const LAYER_EARTH: i32 = 2;

// Soil, grass or packed earth worn `wear` (`kind`) on the ground at `p` with normal `n`, seen
// along each axis it mostly faces (dress.wgsl `axis_face`), so a steep bank is not one
// projection smeared down it.
fn layer_world(kind: i32, p: vec3<f32>, n: vec3<f32>, footprint: f32, wear: f32) -> Layer {
    var blend = pow(abs(n), vec3<f32>(6.0));
    blend = blend / (blend.x + blend.y + blend.z);
    var out: Layer;
    var kept = 0.0;
    for (var axis = 0; axis < 3; axis = axis + 1) {
        let w = blend[axis];
        if (w > 0.02) {
            let f = axis_face(axis, p, n);
            var l: Layer;
            if (kind == LAYER_GRASS) {
                l = grass_on(f.plane, footprint);
            } else if (kind == LAYER_EARTH) {
                l = earth_on(f.plane, footprint, wear);
            } else {
                l = soil_on(f.plane, footprint);
            }
            out.tone = out.tone + l.tone * w;
            out.height = out.height + l.height * w;
            out.gradient = out.gradient + (f.t * l.gradient.x + f.b * l.gradient.y) * w;
            out.roughness = out.roughness + l.roughness * w;
            out.cavity = out.cavity + l.cavity * w;
            out.sheen = out.sheen + l.sheen * w;
            kept = kept + w;
        }
    }
    let k = 1.0 / max(kept, 1e-4);
    out.tone = out.tone * k;
    out.height = out.height * k;
    out.gradient = out.gradient * k;
    out.roughness = out.roughness * k;
    out.cavity = out.cavity * k;
    out.sheen = out.sheen * k;
    return out;
}

@fragment
fn fs_ground(in: MeshOut) -> @location(0) vec4<f32> {
    return finish_weathered(standing_water(ground_surface(in), in.world), in.world, in.clip.xy, 1.0, 1.0);
}

// The ground's surface before the light, its layers laid out from `in.world` and `in.normal` (a
// shattered piece's are where it was at rest: static_mesh/shatter.wgsl).
fn ground_surface(in: MeshOut) -> Surface {
    let geometric = normalize(in.normal);
    let footprint = max(length(fwidth(in.world)) * output_pixel(), 1e-4);
    let glossed = specular_aa(geometric, 0.9) - 0.9;
    return ground_shown(in, geometric, footprint, glossed, ground_material(in.world, geometric, in.color, in.params, footprint));
}

// What the ground is made of at a point, whatever the moment: its colour, the normal its relief
// leans, roughness, how deep in a cavity it lies and its sheen.
struct GroundMaterial {
    base: vec3<f32>,
    n: vec3<f32>,
    roughness: f32,
    cavity: f32,
    sheen: f32,
};

// The ground at `p` seen by a pixel `footprint` metres across, from its mesh's normal, colour and
// `params` there. A function of its arguments alone (no derivatives), so it can be baked
// (land_bake.wgsl).
fn ground_material(p: vec3<f32>, geometric: vec3<f32>, color: vec3<f32>, params: vec3<f32>, footprint: f32) -> GroundMaterial {
    // params.x: bare rock, or paving where negative (terrain `ground_params`): both are drawn
    // as the hard layer `rock`, never together. params.y likewise: soil, or packed earth where
    // negative (matter `Look::Earth`), worn smoother the further it is beyond -1.
    let paved = params.x < 0.0;
    let packed = params.y < 0.0;
    let wear = clamp(-params.y - 1.0, 0.0, 1.0);
    let weights = clamp(vec3<f32>(abs(params.xy), params.z), vec3<f32>(0.0), vec3<f32>(1.0));
    let plain_weight = max(1.0 - weights.x - weights.y - weights.z, 0.0);
    var rock: Layer;
    var soil: Layer;
    var grass: Layer;
    if (weights.x > 0.001) {
        if (paved) {
            rock = paving_layer(p, geometric, footprint);
        } else {
            rock = rock_layer(p, geometric, footprint);
        }
    }
    if (weights.y > 0.001) {
        soil = layer_world(select(LAYER_SOIL, LAYER_EARTH, packed), p, geometric, footprint, wear);
    }
    if (weights.z > 0.001) {
        grass = layer_world(LAYER_GRASS, p, geometric, footprint, 0.0);
    }
    // Height blending: where layers meet, whichever stands higher shows (rock pushes through
    // turf, pebbles through grass), instead of a smear.
    let contrast = 0.6;
    let f = vec4<f32>(
        select(-9.0, weights.x + rock.height * contrast, weights.x > 0.001),
        select(-9.0, weights.y + soil.height * contrast, weights.y > 0.001),
        select(-9.0, weights.z + grass.height * contrast, weights.z > 0.001),
        select(-9.0, plain_weight + 0.5 * contrast, plain_weight > 0.001),
    );
    let top = max(max(f.x, f.y), max(f.z, f.w)) - 0.18;
    var b = max(f - vec4<f32>(top), vec4<f32>(0.0));
    b = b / max(b.x + b.y + b.z + b.w, 1e-4);

    var tone = vec3<f32>(b.w);
    var gradient = vec3<f32>(0.0);
    var roughness = 0.9 * b.w;
    var cavity = b.w;
    var sheen = 0.0;
    if (b.x > 0.0) {
        tone = tone + rock.tone * b.x;
        gradient = gradient + rock.gradient * b.x;
        roughness = roughness + rock.roughness * b.x;
        cavity = cavity + rock.cavity * b.x;
    }
    if (b.y > 0.0) {
        tone = tone + soil.tone * b.y;
        gradient = gradient + soil.gradient * b.y;
        roughness = roughness + soil.roughness * b.y;
        cavity = cavity + soil.cavity * b.y;
    }
    if (b.z > 0.0) {
        tone = tone + grass.tone * b.z;
        gradient = gradient + grass.gradient * b.z;
        roughness = roughness + grass.roughness * b.z;
        cavity = cavity + grass.cavity * b.z;
        sheen = grass.sheen * b.z;
    }

    // Broad variation over tens of metres, so no two hillsides are the same colour.
    let macro_a = fbm_seen(p.xz * (1.0 / 31.0) + vec2<f32>(5.2, 1.3), 3, footprint * (1.0 / 31.0));
    let macro_b = fbm(p.xz * (1.0 / 73.0) + vec2<f32>(9.1, 4.7), 2);
    var base = color * tone * (1.0 + 0.14 * macro_a);
    base = mix(base, base * vec3<f32>(1.08, 1.0, 0.84), clamp(macro_b * 0.9, 0.0, 1.0));

    return GroundMaterial(max(base, vec3<f32>(0.0)), perturb(geometric, gradient), roughness, cavity, sheen);
}

// The ground's surface before the light, made of `m`: the decals lying on it now, and its roughness
// widened by `glossed` where the mesh curves under the pixel (`specular_aa`).
fn ground_shown(in: MeshOut, geometric: vec3<f32>, footprint: f32, glossed: f32, m: GroundMaterial) -> Surface {
    let decal = decals_on(m.base, clamp(m.roughness + glossed, 0.0, 1.0), m.n, geometric, in.world, footprint);
    var s = base_surface(decal.base, decal.n, geometric, decal.roughness, in.material.y * m.cavity * decal.occlusion);
    s.sheen = m.sheen;
    s.emissive = s.emissive + decal.emit;
    return s;
}

// ---- bark -----------------------------------------------------------------------------------

@fragment
fn fs_bark(in: MeshOut) -> @location(0) vec4<f32> {
    let geometric = normalize(in.normal);
    // params: around and along the branch, metres.
    let uv = in.params.xy;
    let footprint = max(length(fwidth(uv)) * output_pixel(), 1e-4);
    let q = vec2<f32>(uv.x * 5.5, uv.y * 0.9);
    let body = fbm_d(q, 4, footprint * 5.5);
    // Plates between furrows that run along the branch.
    let ridge = 1.0 - abs(body.x);
    let plates = ridge * ridge;
    let fine = fbm(vec2<f32>(uv.x * 22.0, uv.y * 4.0), 2);
    let h = plates * 0.8 + fine * 0.1;
    // Bump from the height's screen-space change (needs uniform control flow: no branches above).
    let dpx = dpdx(in.world);
    let dpy = dpdy(in.world);
    let dhx = dpdx(h) * 0.012;
    let dhy = dpdy(h) * 0.012;
    let r1 = cross(dpy, geometric);
    let r2 = cross(geometric, dpx);
    let det = dot(dpx, r1);
    let surface_gradient = sign(det) * (dhx * r1 + dhy * r2);
    let n = normalize(abs(det) * geometric - surface_gradient);
    let lichen = smoothstep(0.35, 0.7, fbm(uv * vec2<f32>(1.3, 0.5) + in.anchor.xz, 3) * 0.5 + 0.5);
    var base = in.color * (0.55 + 0.7 * plates);
    base = mix(base, base * vec3<f32>(1.2, 1.35, 1.0) + vec3<f32>(0.03, 0.04, 0.02), lichen * 0.45);
    let roughness = specular_aa(geometric, 0.88);
    let occlusion = in.material.y * mix(0.55, 1.0, plates);
    if (mesh_gone(in)) {
        discard;
    }
    // Snow rides along the tops of boughs; rain darkens the bark.
    return finish_weathered(base_surface(base, n, geometric, roughness, occlusion), in.world, in.clip.xy, 0.9, 0.8);
}

// ---- stone ----------------------------------------------------------------------------------

// Stone on one plane: (relief 0..1, d/du, d/dv) per metre. Lumps of a few decimetres, grain of a
// few centimetres; finer than a pixel fades out.
fn stone_relief(uv: vec2<f32>, footprint: f32) -> vec3<f32> {
    let lumps = fbm_d(uv * 1.7, 3, footprint * 1.7);
    let grain = fbm_d(uv * 9.0 + vec2<f32>(5.2, 1.7), 3, footprint * 9.0);
    // Pits: small round hollows where weathering took out a crystal or two, in some cells.
    let scale = 16.0;
    let c = cells(uv * scale + vec2<f32>(3.3, 8.1));
    let r = length(c.offset);
    let size = 0.18 + 0.2 * fract(c.id * 13.7);
    let pit_fade = clamp(1.5 - footprint * scale * 1.5, 0.0, 1.0) * step(0.62, c.id);
    let bowl = clamp(1.0 - r / size, 0.0, 1.0);
    let pit = bowl * bowl * pit_fade;
    // d(pit)/duv: deepest at the cell's centre, which `offset` points to.
    let pit_grad = select(vec2<f32>(0.0), c.offset / max(r, 1e-4) * 2.0 * bowl / size * scale * pit_fade, bowl > 0.0);
    let h = 0.5 + 0.3 * lumps.x + 0.18 * grain.x - 0.3 * pit;
    let g = 0.3 * lumps.yz * 1.7 + 0.18 * grain.yz * 9.0 - 0.3 * pit_grad * 0.08;
    return vec3<f32>(h, g);
}

@fragment
fn fs_stone(in: MeshOut) -> @location(0) vec4<f32> {
    let s = stone_surface(in);
    if (mesh_gone(in)) {
        discard;
    }
    return finish_weathered(s, in.world, in.clip.xy, 0.6, 1.0);
}

// Stone's surface before the light, its grain laid out from `in.world` and `in.normal` (a
// shattered piece's are where it was at rest: static_mesh/shatter.wgsl).
fn stone_surface(in: MeshOut) -> Surface {
    let geometric = normalize(in.normal);
    let p = in.world;
    let footprint = max(length(fwidth(p)) * output_pixel(), 1e-4);
    var blend = pow(abs(geometric), vec3<f32>(4.0));
    blend = blend / (blend.x + blend.y + blend.z);
    let rx = stone_relief(vec2<f32>(p.z, p.y), footprint);
    let ry = stone_relief(p.xz, footprint);
    let rz = stone_relief(p.xy, footprint);
    let h = clamp(rx.x * blend.x + ry.x * blend.y + rz.x * blend.z, 0.0, 1.0);
    let gradient = vec3<f32>(0.0, rx.z, rx.y) * blend.x + vec3<f32>(ry.y, 0.0, ry.z) * blend.y + vec3<f32>(rz.y, rz.z, 0.0) * blend.z;
    let moss = clamp(in.params.x, 0.0, 1.0);
    // Moss ends in a fuzzy edge that follows the grain.
    let m = smoothstep(0.25, 0.75, moss + (h - 0.5) * 0.6);

    // Granular speckle (light feldspar, dark mica), merging to the mean far away.
    let speck_fade = clamp(1.4 - footprint * 70.0, 0.0, 1.0);
    let k = 70.0;
    let speck = (noise(vec2<f32>(p.z, p.y) * k) * blend.x + noise(p.xz * k + 7.1) * blend.y + noise(p.xy * k + 3.7) * blend.z)
        * speck_fade;
    var base = in.color * (0.72 + 0.5 * h) * (1.0 + 0.3 * speck * (1.0 - m));
    // Pale lichen in patches on the open stone.
    let lichen = smoothstep(0.62, 0.8, fbm(p.xz * 1.1 + vec2<f32>(p.y * 0.8, 2.0), 3) * 0.5 + 0.5) * (1.0 - m);
    base = mix(base, base * vec3<f32>(1.3, 1.32, 1.12) + vec3<f32>(0.02, 0.022, 0.012), lichen * 0.6);
    // Moss: a soft, darker green pile where the vertex colour says, with tufts.
    let tufts = (noise(vec2<f32>(p.z, p.y) * 30.0) * blend.x + noise(p.xz * 30.0) * blend.y + noise(p.xy * 30.0) * blend.z)
        * clamp(1.4 - footprint * 30.0, 0.0, 1.0);
    base = mix(base, in.color * (0.72 + 0.45 * h) * (1.0 + 0.25 * tufts), m);

    let n = perturb(geometric, gradient * mix(0.045, 0.012, m));
    let roughness = specular_aa(geometric, mix(0.72 + 0.12 * (1.0 - h), 0.95, m));
    let occlusion = in.material.y * mix(0.62, 1.0, smoothstep(0.2, 0.6, h));
    return base_surface(base, n, geometric, roughness, occlusion);
}

// ---- textured -------------------------------------------------------------------------------
// A scan's own maps (scenery.rs): bindings after the impostor's (impostor.wgsl), which this
// module declares in group 1 too.

@group(1) @binding(3) var scan_base: texture_2d<f32>;
@group(1) @binding(4) var scan_normal: texture_2d<f32>;
@group(1) @binding(5) var scan_orm: texture_2d<f32>;
@group(1) @binding(6) var scan_sampler: sampler;

// A tangent-space normal `t` (OpenGL's convention: +y up the image, which is -v in glTF's
// coordinates) at `p` with coordinates `uv` on a surface whose normal is `n`, in world space: the
// frame from the screen-space derivatives of `p` and `uv` (Schüler's cotangent frame, by the
// sign of its determinant right on a screen whose y runs down), so no vertex carries a tangent.
fn scan_normal_world(n: vec3<f32>, p: vec3<f32>, uv: vec2<f32>, t: vec3<f32>) -> vec3<f32> {
    let dp1 = dpdx(p);
    let dp2 = dpdy(p);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    let tangent = dp2perp * duv1.x + dp1perp * duv2.x;
    let bitangent = dp2perp * duv1.y + dp1perp * duv2.y;
    let scale = sign(dot(dp1, dp2perp)) * inverseSqrt(max(max(dot(tangent, tangent), dot(bitangent, bitangent)), 1e-20));
    return normalize(tangent * scale * t.x - bitangent * scale * t.y + n * t.z);
}

// The light of hot rock glowing `glow` times its own (`MeshInstance::glowing`: an effect's debris):
// yellow-white at its hottest, cooling through orange to a dull red, most in the darkest of its
// colour (its cracks and pits, where the heat shows through the crust) and a little over the rest.
fn hot_rock(base: vec3<f32>, glow: f32) -> vec3<f32> {
    if (glow <= 0.0) {
        return vec3<f32>(0.0);
    }
    let heat = clamp(glow / 4.0, 0.0, 1.0);
    let colour = mix(vec3<f32>(1.0, 0.09, 0.01), mix(vec3<f32>(1.0, 0.32, 0.04), vec3<f32>(1.0, 0.7, 0.35), heat), sqrt(heat));
    let dark = 1.0 - smoothstep(0.03, 0.22, dot(base, vec3<f32>(0.2126, 0.7152, 0.0722)));
    return colour * glow * (0.12 + 0.88 * dark * dark);
}

@fragment
fn fs_textured(in: MeshOut) -> @location(0) vec4<f32> {
    let geometric = normalize(in.normal);
    let scan = scan_texel(in.params.xy, in.world);
    let n = scan_normal_world(geometric, in.world, in.params.xy, scan.n);
    return scan_shaded(in, geometric, scan.base * in.color, n, scan.orm);
}

// A scan's maps at `uv`, and what goes on below their texels: before any discard (its derivatives).
struct ScanTexel {
    base: vec3<f32>,
    n: vec3<f32>,
    orm: vec3<f32>,
};

fn scan_texel(uv: vec2<f32>, world: vec3<f32>) -> ScanTexel {
    let n = mapped_normal(textureSampleBias(scan_normal, scan_sampler, uv, view.wind.w));
    let orm = textureSampleBias(scan_orm, scan_sampler, uv, view.wind.w).rgb;
    let size = vec2<f32>(textureDimensions(scan_base, 0));
    let finer = finer_than_map(uv * size, map_laid(uv, size, world), n, orm.g, finer_relief(orm.g, orm.b, 0.0));
    let base = textureSampleBias(scan_base, scan_sampler, uv, view.wind.w).rgb * finer.tone;
    return ScanTexel(base, finer.n, vec3<f32>(orm.r, finer.roughness, orm.b));
}

// A scan's surface lit: its tinted base colour, world normal and ORM at the fragment `in`, its
// geometric normal `geometric`. What `fs_textured` and `fs_layered` share.
fn scan_shaded(in: MeshOut, geometric: vec3<f32>, base: vec3<f32>, n: vec3<f32>, orm: vec3<f32>) -> vec4<f32> {
    // Gloss smooths the scan's own roughness (wet stone and bark), as it does every surface's.
    let roughness = specular_aa(geometric, clamp(orm.g * gloss_roughness(in.material.x), 0.04, 1.0));
    var surface = base_surface(base, n, geometric, roughness, in.material.y * orm.r);
    surface.metalness = orm.b;
    surface.emissive = hot_rock(base, in.glow);
    if (mesh_gone(in)) {
        discard;
    }
    return finish_weathered(surface, in.world, in.clip.xy, 0.7, 1.0);
}

// ---- layered --------------------------------------------------------------------------------
// A scan with an overlay (scenery.rs `upload_layered_mesh`): a second set of maps in the bindings
// after the decode uniform (the layered group, pipelines/layouts.rs), sampled at the overlay's
// own coordinates with the scan's sampler. Only layered pipelines bind them.

@group(1) @binding(8) var layer_base: texture_2d<f32>;
@group(1) @binding(9) var layer_normal: texture_2d<f32>;
@group(1) @binding(10) var layer_orm: texture_2d<f32>;

// The overlay's base-colour alpha lays its colour, normal and ORM over the scan's; the surface
// stays opaque.
@fragment
fn fs_layered(in: MeshOut, @location(10) layer_uv: vec2<f32>) -> @location(0) vec4<f32> {
    let geometric = normalize(in.normal);
    let uv = in.params.xy;
    // Sampled before any discard: derivatives need every fragment of the quad.
    let scan = scan_texel(uv, in.world);
    let over = textureSampleBias(layer_base, scan_sampler, layer_uv, view.wind.w);
    let over_t = mapped_normal(textureSampleBias(layer_normal, scan_sampler, layer_uv, view.wind.w));
    let over_orm = textureSampleBias(layer_orm, scan_sampler, layer_uv, view.wind.w).rgb;
    // The two sets of coordinates may run (and turn) independently: each normal is resolved in
    // its own frame before they are blended.
    let n = scan_normal_world(geometric, in.world, uv, scan.n);
    let over_n = scan_normal_world(geometric, in.world, layer_uv, over_t);
    let a = over.a;
    return scan_shaded(in, geometric, mix(scan.base, over.rgb, a) * in.color, normalize(mix(n, over_n, a)), mix(scan.orm, over_orm, a));
}

// ---- foliage --------------------------------------------------------------------------------

// The cards' shapes baked (leaf_cards.rs), each mip level traced at its own texels' size: one
// filtered read where tracing a shape costs a loop over its leaves.

// Where they start in the baked maps, after the noise lattice.
const LEAF_LAYER: i32 = 2;
// The pixel's size on a card (`foliage_leaf`) at which the bake's finest texels are as large.
const LEAF_TEXEL: f32 = 1.4142 / 256.0;

// The card at this fragment: its coverage, then its shading and its tone under it (leaf_bake.wgsl).
fn baked_card(params: vec3<f32>) -> vec3<f32> {
    let uv = params.xy;
    // The gradients of the unwrapped coordinates: `fract` jumps nowhere inside a card, its own
    // derivatives would at a quad straddling two.
    return textureSampleGrad(baked_maps, baked_sampler, fract(uv), LEAF_LAYER + card_layer(params), dpdx(uv) * output_pixel(), dpdy(uv) * output_pixel()).xyz;
}

// How much of the card shows at this fragment, as `leaf_card(params, blur).x` traces it with
// the pixel's size on the card for `blur`: the depth-only passes' (shadows, the prepass) outline.
fn baked_cover(params: vec3<f32>) -> f32 {
    return baked_card(params).x;
}

// How much of a card shows seen from `eye`: cards seen edge-on fade out (they would show as thin
// slivers), except blades, which are thin anyway.
fn card_facing(world: vec3<f32>, params: vec3<f32>) -> f32 {
    let face = cross(dpdx(world), dpdy(world));
    let v = normalize(view.eye.xyz - world);
    let facing = abs(dot(normalize(face + vec3<f32>(1e-9)), v));
    return select(smoothstep(0.06, 0.28, facing), 1.0, params.z > 1.5);
}

// How much of a card shows in the way of the camera's subject: none within two metres of the line
// from the eye to it (and of the eye), all from three and a half on. A camera brushing past
// a tree, or set down in its crown by a wall beside you, would otherwise see nothing but the
// leaves in front of its lens (a dark screen of needles). Blades (grass, reeds: low and seen
// through) and a tended plant's cards (`Pattern::TENDED`: a yard's tree is no larger than the
// clearing) are cleared only in a cone that narrows to a little round the subject, or every tuft
// and pot a figure passes would fade out and in as the camera follows it.
const CLEAR_AT_EYE: vec2<f32> = vec2<f32>(2.0, 3.5);
const NARROW_AT_SUBJECT: vec2<f32> = vec2<f32>(0.8, 1.3);
fn clear_view(world: vec3<f32>, params: vec3<f32>) -> f32 {
    if (view.subject.w < 0.5) {
        return 1.0;
    }
    let eye = view.eye.xyz;
    let line = view.subject.xyz - eye;
    let t = clamp(dot(world - eye, line) / max(dot(line, line), 1e-6), 0.0, 1.0);
    let narrow = params.z > 1.5 || abs(params.z - round(params.z)) > 0.1; // (Interpolated, a needle's 1 may fall a hair short.)
    let clear = select(CLEAR_AT_EYE, mix(CLEAR_AT_EYE, NARROW_AT_SUBJECT, t), narrow);
    return smoothstep(clear.x, clear.y, distance(world, eye + line * t));
}

fn leaf_card(params: vec3<f32>, blur: f32) -> vec3<f32> {
    let uv = fract(params.xy);
    // Blades share their shape, each its own tone by the card's offset.
    if (params.z > 1.5) {
        return blade(uv, i32(floor(params.x)) * 7 + i32(floor(params.y)) * 131, blur);
    }
    return card_shape(card_layer(params), uv, blur);
}

// What a leaf card shows at this fragment (`leaf_card`), its coverage faded where the card is
// seen edge-on or stands in the way of the camera's subject: what `fs_foliage` and its
// depth-first draw both cover, so the samples they write agree.
fn foliage_leaf(in: MeshOut) -> vec3<f32> {
    let blur = max(length(fwidth(in.params.xy)) * output_pixel(), 1e-4);
    // Read before the branch: its derivatives want every pixel of the quad.
    let baked = baked_card(in.params);
    var leaf = vec3<f32>(baked.x, vec2<f32>(baked.y * LEAF_SHADE_MOST, baked.z) / max(baked.x, 1e-3));
    // Blades carry their own tone; a card drawn larger than the bake is traced, so it stays crisp.
    if (in.params.z > 1.5 || blur < LEAF_TEXEL) {
        leaf = leaf_card(in.params, blur);
    }
    leaf.x = leaf.x * card_facing(in.world, in.params) * clear_view(in.world, in.params);
    return leaf;
}

// Leaves' light: `leaf` of the surface `s` (of `base` before the weather) is leaves, which pass
// light on. What a crown's outer leaves shade still glows a little, more so near the outside of the
// crown (`open`), and the sun comes through them: strongest looking towards it past them, and on
// the shaded side of the crown.
fn shade_leaves(s: Surface, base: vec3<f32>, world: vec3<f32>, ao: f32, shadow: f32, open: f32, leaf: f32) -> vec3<f32> {
    let lit = mix(shadow, 1.0, mix(0.08, 0.3, open) * leaf);
    let v = normalize(view.eye.xyz - world);
    let l = scene.sun_dir.xyz;
    let through = pow(clamp(dot(-v, l), 0.0, 1.0), 4.0);
    let back = clamp(-dot(s.geometric, l) * 0.5 + 0.35, 0.0, 1.0);
    let transmit = base * vec3<f32>(0.95, 1.2, 0.45) * (0.6 * through + 0.2 * back);
    return shade_surface(s, world, ao, lit) + transmit * scene.sun_color.rgb * lit * open * leaf;
}

@fragment
fn fs_foliage(in: MeshOut) -> @location(0) vec4<f32> {
    let leaf = foliage_leaf(in);
    // (An atlas's texel is a leaf or is not, whatever the scene is multisampled to.)
    let cut = select(scene.wind.w, 0.5, baking() != 0u);
    if (leaf.x < cut || dissolved(in.clip.xy, in.dissolve)) {
        discard;
    }
    // Bent normals (pointing out of the crown) shade the cards like one volume.
    let n = normalize(in.normal);
    // Each leaf a little different: yellower, bluer, darker.
    let variation = mix(vec3<f32>(0.82, 0.9, 0.86), vec3<f32>(1.16, 1.1, 0.8), leaf.z);
    let base = in.color * variation * leaf.y;
    let open = in.material.y;
    // Rough enough that bent crown normals at grazing angles do not light up in white sheets.
    // Snow settles on the crown's upper cards; rain leaves the leaves a little darker and glossier.
    if (baking() != 0u) {
        return bake_output(base_surface(base, n, n, 0.78, open), in.world, 1.0);
    }
    let s = weathered(base_surface(base, n, n, 0.78, open), in.world, 0.3, 0.9);
    let depth = view_depth(in.world);
    let ao = screen_ao(in.clip.xy, depth);
    let shadow = sun_shadow(in.world, n, depth);
    let out = encode_hdr(apply_fog(shade_leaves(s, base, in.world, ao, shadow, open, 1.0), in.world));
    return vec4<f32>(out.rgb, leaf.x * (1.0 - in.thin));
}

// Foliage drawn first in the scene pass, its depth alone (`Pass::DepthFirst`): the coverage
// `fs_foliage` writes (its discards, and its alpha to coverage), into the depth and none of the
// colour. Shaded afterwards over its own depth, only the front leaf of a crown is shaded at each
// sample, and nothing the crowns hide behind them is shaded at all.
@fragment
fn fs_foliage_depth(in: MeshOut) -> @location(0) vec4<f32> {
    let leaf = foliage_leaf(in);
    if (leaf.x < scene.wind.w || dissolved(in.clip.xy, in.dissolve)) {
        discard;
    }
    return vec4<f32>(0.0, 0.0, 0.0, leaf.x * (1.0 - in.thin));
}

// The depth alone of what is drawn first in the scene pass and never discards (the ground:
// `Pass::DepthFirst`); it writes none of the colour.
@fragment
fn fs_depth_first() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}

// Blades (reeds, grass) stay out of the prepass, as ground cover does: a blade a pixel or two
// across is under one at the prepass's half resolution, so it would come and go there as the
// camera moves, and the contact shadows and occlusion marched against it would flicker on the
// ground around every tuft. Their sun shadows are the shadow map's.
@fragment
fn fs_foliage_prepass(in: MeshOut) -> @location(0) vec4<f32> {
    // Before any branch: `card_facing` and `baked_cover` take derivatives, which WGSL allows
    // only in uniform control flow (the right of a `||` on a varying is not; browsers refuse the
    // shader).
    let shown = baked_cover(in.params) * card_facing(in.world, in.params) * clear_view(in.world, in.params);
    if (in.params.z > 1.5 || shown < 0.5 || dissolved(in.clip.xy, in.dissolve)) {
        discard;
    }
    return prepass_output(normalize(in.normal), in.world);
}

struct FoliageShadowOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) params: vec3<f32>,
};

@vertex
fn vs_foliage_shadow(raw: MeshIn) -> FoliageShadowOut {
    let v = mesh_in(raw);
    var out: FoliageShadowOut;
    out.clip = view.view_proj * vec4<f32>(mesh_world(v), 1.0);
    out.params = v.params;
    return out;
}

@fragment
fn fs_foliage_shadow(in: FoliageShadowOut) {
    if (baked_cover(in.params) < 0.5) {
        discard;
    }
}

// ---- water ----------------------------------------------------------------------------------

// The water's surface slope (d/dx, d/dz) here and now: a few octaves of noise drifting with the
// wind at different speeds, calmer where it is shallow.
fn wave_slope(p: vec2<f32>, footprint: f32, calm: f32) -> vec2<f32> {
    let t = scene.wind.z;
    let speed = length(scene.wind.xy);
    let dir = kept_heading();
    let side = vec2<f32>(-dir.y, dir.x);
    let strength = (0.006 + 0.004 * min(speed, 8.0)) * calm;
    var slope = vec2<f32>(0.0);
    // Long swell, then ever finer ripples riding on it, each moving with the wind at its own
    // speed (shorter waves are slower).
    let scales = array<f32, 5>(0.3, 0.75, 1.8, 4.1, 9.0);
    let speeds = array<f32, 5>(0.55, 0.85, 1.25, 1.8, 2.6);
    let weights = array<f32, 5>(1.0, 0.75, 0.5, 0.32, 0.2);
    for (var i = 0; i < 5; i = i + 1) {
        let k = scales[i];
        let fade = clamp(1.4 - footprint * k * 1.5, 0.0, 1.0);
        if (fade <= 0.0) {
            break;
        }
        // Waves stretched across the wind, moving with it.
        let q = vec2<f32>(dot(p, dir), dot(p, side) * 0.6) * k - vec2<f32>(t * speeds[i], 0.0) + f32(i) * 13.7;
        let n = noise_d(q);
        let g = n.yz * vec2<f32>(1.0, 0.6) * weights[i] * fade;
        slope = slope + dir * g.x + side * g.y;
    }
    return slope * strength * 1.1;
}

// What water reflects in direction `r` (unit, pointing up) from `world`: the sky and its clouds
// above the land around the lake, and below that skyline the land itself (we have no picture of
// it): dark shores and forest, paler bare ridges higher up, hazed with distance. The skyline's
// height varies with direction and place, so the shore line in the water is irregular.
fn water_reflection(world: vec3<f32>, r: vec3<f32>) -> vec3<f32> {
    let flat_r = normalize(r.xz + vec2<f32>(1e-4, 0.0));
    let ridge = fbm(flat_r * 2.2 + world.xz * 0.004 + vec2<f32>(3.7, 1.3), 3) * 0.5 + 0.5;
    let trees = fbm(flat_r * 24.0 + world.xz * 0.03, 2) * 0.5 + 0.5;
    let skyline = 0.05 + 0.2 * ridge * ridge + 0.025 * trees;
    let land = 1.0 - smoothstep(skyline - 0.012, skyline + 0.004, r.y);
    var color = sky_with_clouds(normalize(vec3<f32>(r.x, max(r.y, 0.02), r.z)), false, 4);
    if (land > 0.0) {
        // Forest low down, rock and dry grass towards the crest; lit by the sky and, on the slopes
        // facing it, the sun.
        let up = vec3<f32>(0.0, 1.0, 0.0);
        let sun = scene.sun_dir.xyz;
        let facing = clamp(0.35 - dot(flat_r, normalize(sun.xz + vec2<f32>(1e-4, 0.0))) * 0.45, 0.0, 1.0);
        let crest = smoothstep(skyline * 0.4, skyline, r.y) * smoothstep(0.08, 0.2, skyline);
        let albedo = mix(vec3<f32>(0.028, 0.05, 0.026), vec3<f32>(0.12, 0.11, 0.09), crest);
        // (Crowns and slopes shade much of themselves.)
        let lit = (sh_irradiance(up) + scene.sun_color.rgb * sun.y * facing * 0.6) * 0.6;
        // As far as the shore across, roughly.
        let across = world + r * 60.0;
        let shore = apply_fog(albedo * lit, across);
        color = mix(color, shore, land);
    }
    return color;
}

@fragment
fn fs_water(in: MeshOut) -> @location(0) vec4<f32> {
    let depth_below = in.params.x;
    // (A pixel of what is drawn even under temporal anti-aliasing: ripples move, so no history holds
    // detail finer than that.)
    let footprint = max(length(fwidth(in.world)), 1e-4);
    let calm = smoothstep(0.0, 1.2, depth_below) * 0.7 + 0.3;
    // Rain rings the water where it falls on it.
    let rain = scene.weather.x * shelter_open(in.world, 0.1) * clamp(1.4 - footprint * 6.0, 0.0, 1.0);
    let slope = wave_slope(in.world.xz, footprint, calm) + rain_rings(in.world.xz, scene.wind.z) * rain * 0.12;
    let n = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let v = normalize(view.eye.xyz - in.world);
    let n_v = clamp(dot(n, v), 1e-3, 1.0);
    let fresnel = 0.02 + 0.98 * pow(1.0 - n_v, 5.0);
    let distance = view_depth(in.world);
    let shadow = sun_shadow(in.world, up, distance);

    // What the surface reflects, and the sun as sharp glints.
    var r = reflect(-v, n);
    r = normalize(vec3<f32>(r.x, abs(r.y), r.z));
    let reflected = water_reflection(in.world, r);
    let l = scene.sun_dir.xyz;
    let h = normalize(l + v);
    let a = 0.008 + 0.03 * clamp(footprint * 0.4, 0.0, 1.0);
    let n_l = clamp(dot(n, l), 0.0, 1.0);
    let glint = d_ggx(clamp(dot(n, h), 0.0, 1.0), a) * v_smith(n_v, n_l, a) * n_l;
    let sun = scene.sun_color.rgb * glint * f_schlick(vec3<f32>(0.02), clamp(dot(l, h), 0.0, 1.0)) * shadow;

    // Light scattered back from inside the water: its colour, lit by the sky and the sun.
    let lit = sh_irradiance(up) + scene.sun_color.rgb * clamp(l.y, 0.0, 1.0) * shadow * 0.3;
    let body = in.color * lit;
    // How much of the bed below is hidden: by depth, and along a slanted view.
    let path = max(depth_below, 0.0) / max(dot(v, up), 0.12);
    let murk = 1.0 - exp(-path * 0.5);
    // Seen: the reflection (fresnel), else the water's own light, over what shows of the bed
    // (drawn already, behind). Premultiplied: out = light added + bed · (1 - alpha), so glints
    // over clear shallows keep all their light.
    let alpha_water = 1.0 - (1.0 - fresnel) * (1.0 - murk);
    var added = reflected * fresnel + body * murk * (1.0 - fresnel) + sun;
    // Wet sheen and a little foam where it laps the shore.
    let foam_noise = fbm(in.world.xz * 2.2 + vec2<f32>(scene.wind.z * 0.12, 0.0), 3) * 0.5 + 0.5;
    let edge = 1.0 - smoothstep(0.0, 0.14, depth_below);
    let foam = edge * smoothstep(0.5, 0.8, foam_noise) * 0.35;
    added = mix(added, lit * 0.75, foam);
    var alpha = alpha_water + foam * (1.0 - alpha_water);
    let shore = smoothstep(0.0, 0.04, depth_below);
    added = added * shore;
    alpha = clamp(alpha * shore, 0.0, 1.0);
    // The air in front: the bed behind is fogged already, so only the light this surface adds,
    // and the air's own light in proportion to what it hides, go on top.
    let air = apply_fog(vec3<f32>(0.0), in.world);
    let out = apply_fog(added, in.world) - air * (1.0 - alpha);
    return vec4<f32>(encode_hdr(max(out, vec3<f32>(0.0))).rgb, alpha);
}

// ---- impostor baking (impostor.rs) ------------------------------------------------------------
// The bake draws a prop's own meshes with their own shading, but `baking()` (common.wgsl) makes
// their fragments write what the atlas keeps instead of light: see `bake_output`.

// An impostor keeps its occlusion in so much of a channel: a leaf at its top, anything else at its
// foot, and what lies between tells the two apart where the atlas's levels have mixed them.
const BAKED_OCCLUSION: f32 = 0.45;

// What a baked fragment of `s` at `world` writes: albedo (mode 1), or normal, depth and occlusion
// (mode 2), with whether it is a `leaf` (1, else 0) in the last. The bake places the prop's sphere at
// the origin and its eye twice its radius off.
fn bake_output(s: Surface, world: vec3<f32>, leaf: f32) -> vec4<f32> {
    if (baking() == 1u) {
        return vec4<f32>(s.base, 1.0);
    }
    let radius = length(view.eye.xyz) * 0.5;
    let depth = clamp((view_depth(world) - radius) / (2.0 * radius), 0.0, 1.0);
    // The normal as the frame sees it (right, up, towards its eye): what it shows faces it, so the
    // octahedron's fold, across which no two codes may be averaged, is behind.
    let n = (view.view * vec4<f32>(s.n, 0.0)).xyz;
    return vec4<f32>(octahedral(n) * 0.5 + 0.5, depth, s.occlusion * BAKED_OCCLUSION + leaf * (1.0 - BAKED_OCCLUSION));
}

// A direction (any length) → the octahedron, -1..1 each way; a zero one lands on +Z, as
// `integra_math::vec::octahedral` has it (whose quantisations `octahedral_decode` reads back).
fn octahedral(n: vec3<f32>) -> vec2<f32> {
    let l1 = abs(n.x) + abs(n.y) + abs(n.z);
    if (!(l1 > 0.0)) {
        return vec2<f32>(0.0);
    }
    let p = n.xy / l1;
    if (n.z >= 0.0) {
        return p;
    }
    return (1.0 - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
}
