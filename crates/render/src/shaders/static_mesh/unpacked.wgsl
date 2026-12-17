// Static meshes' vertices unpacked (`Settings::packed_vertices` off; static_mesh.rs, *Vertex
// formats*): every attribute 32-bit, read as it is.

struct MeshIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) occlusion_sway: vec2<f32>,
    @location(4) params: vec3<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
    @location(9) tint: vec4<f32>,
};
fn mesh_in(v: MeshIn) -> MeshVertex {
    return MeshVertex(v.position, v.normal, v.color, v.occlusion_sway, v.params, v.m0, v.m1, v.m2, v.m3, v.tint);
}

alias TexturedIn = MeshIn;
fn textured_in(v: TexturedIn) -> MeshVertex {
    var out = mesh_in(v);
    out.params.z = 0.0;
    return out;
}
// A layered scan's vertex (`vs_layered`): rigid, its occlusion in `params.z`, its overlay's
// coordinates where a textured vertex's occlusion and sway are.
fn layered_in(v: TexturedIn) -> MeshVertex {
    var out = mesh_in(v);
    out.occlusion_sway = vec2<f32>(v.params.z, 0.0);
    out.params.z = 0.0;
    return out;
}

struct MergedIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) occlusion_gloss: vec2<f32>,
    @location(4) params: vec3<f32>,
};
fn merged_in(v: MergedIn) -> MergedVertex {
    return MergedVertex(v.position, v.normal, v.color, v.occlusion_gloss, v.params);
}

struct MergedPlainIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) occlusion_gloss: vec2<f32>,
};
fn merged_plain_in(v: MergedPlainIn) -> MergedVertex {
    return MergedVertex(v.position, v.normal, v.color, v.occlusion_gloss, vec3<f32>(0.0));
}

struct BuiltIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) frame: vec2<f32>,
    @location(4) edges: vec4<f32>,
    @location(5) surface: vec3<f32>,
    @location(6) codes: vec3<u32>,
    @location(7) m0: vec4<f32>,
    @location(8) m1: vec4<f32>,
    @location(9) m2: vec4<f32>,
    @location(10) m3: vec4<f32>,
    @location(11) tint: vec4<f32>,
};
fn built_in(v: BuiltIn) -> BuiltVertex {
    return BuiltVertex(v.position, v.normal, v.color, v.frame, v.edges, v.surface, v.codes, v.m0, v.m1, v.m2, v.m3, v.tint);
}

// A shattered mesh's own vertex (static_mesh/shatter.wgsl): a mesh's, or a building's, without
// an instance (its fragment and its object's launch come beside it).
struct ShatterMeshIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) occlusion_sway: vec2<f32>,
    @location(4) params: vec3<f32>,
};
fn shatter_mesh_in(v: ShatterMeshIn) -> MeshVertex {
    let none = vec4<f32>(0.0);
    return MeshVertex(v.position, v.normal, v.color, v.occlusion_sway, v.params, none, none, none, none, vec4<f32>(1.0));
}

struct ShatterBuiltIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) frame: vec2<f32>,
    @location(4) edges: vec4<f32>,
    @location(5) surface: vec3<f32>,
    @location(6) codes: vec3<u32>,
};
fn shatter_built_in(v: ShatterBuiltIn) -> BuiltVertex {
    let none = vec4<f32>(0.0);
    return BuiltVertex(v.position, v.normal, v.color, v.frame, v.edges, v.surface, v.codes, none, none, none, none, vec4<f32>(1.0));
}
