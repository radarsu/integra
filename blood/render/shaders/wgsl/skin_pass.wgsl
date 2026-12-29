// Compute skinning (meshes/skinning.blood): every vertex of one model instance skinned and placed in the
// world once a frame, as skin.wgsl's `skin_centre` and `skinned_world` do it in a vertex
// shader, into three vec4s (skin_compute.wgsl reads them back) from `draw.params.w` on.

@group(0) @binding(0) var<uniform> draw: Draw;
@group(0) @binding(1) var<storage, read_write> skinned_vertices: array<vec4<f32>>;
// The model's vertices as uploaded (ig.model.Vertex), word by word.
@group(1) @binding(0) var<storage, read> vertices: array<u32>;

// Words per vertex, and where each attribute starts (ig.model.Vertex's fields).
const VERTEX_WORDS: u32 = 21u;
const AT_NORMAL: u32 = 3u;
const AT_TANGENT: u32 = 6u;
const AT_JOINTS: u32 = 12u;
const AT_WEIGHTS: u32 = 13u;
const AT_CENTRE: u32 = 18u;
// Invocations per workgroup (meshes/skinning.blood `SKIN_WORKGROUP`).
const WORKGROUP: u32 = 64u;

fn bone(j: u32) -> SkinBone {
    let i = min(j, MAX_BONES - 1u) * 2u;
    return SkinBone(draw.bones[i], draw.bones[i + 1u]);
}

fn vec3_at(at: u32) -> vec3<f32> {
    return vec3<f32>(bitcast<f32>(vertices[at]), bitcast<f32>(vertices[at + 1u]), bitcast<f32>(vertices[at + 2u]));
}

@compute @workgroup_size(WORKGROUP)
fn cs_skin(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = arrayLength(&vertices) / VERTEX_WORDS;
    if (id.x >= count) {
        return;
    }
    let at = id.x * VERTEX_WORDS;
    let packed = vertices[at + AT_JOINTS];
    let joints = vec4<u32>(packed & 255u, (packed >> 8u) & 255u, (packed >> 16u) & 255u, packed >> 24u);
    let weights = unpack4x8unorm(vertices[at + AT_WEIGHTS]);
    let s = skin_centre(bone(joints.x), bone(joints.y), bone(joints.z), bone(joints.w), weights, vec3_at(at),
        vec3_at(at + AT_CENTRE));
    let out = skinned_world(draw.model, s, vec3_at(at + AT_NORMAL), vec3_at(at + AT_TANGENT));
    let to = (u32(draw.params.w) + id.x) * 3u;
    skinned_vertices[to] = vec4<f32>(out.position, out.normal.x);
    skinned_vertices[to + 1u] = vec4<f32>(out.normal.yz, out.tangent.xy);
    skinned_vertices[to + 2u] = vec4<f32>(out.tangent.z, out.up);
}
