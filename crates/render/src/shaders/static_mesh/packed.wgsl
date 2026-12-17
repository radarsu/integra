// Static meshes' vertices packed (`Settings::packed_vertices`; static_mesh.rs, *Vertex formats*,
// and packed.rs): normals on the octahedron (snorm16x2), colours as 8-bit sRGB (unorm8x4) or,
// in merged sets, half floats with what shares their slot; occlusion, sway, gloss and merged
// params as half floats; positions, params and building frames f32 as before.

struct MeshIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec2<f32>,
    // rgb: sRGB; a unused
    @location(2) color: vec4<f32>,
    @location(3) occlusion_sway: vec2<f32>,
    @location(4) params: vec3<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
    @location(9) tint: vec4<f32>,
};
fn mesh_in(v: MeshIn) -> MeshVertex {
    return MeshVertex(
        v.position, octahedral_decode(v.normal), srgb_decode(v.color.rgb), v.occlusion_sway, v.params,
        v.m0, v.m1, v.m2, v.m3, v.tint,
    );
}

// A scan's positions and UVs are normalized by the vertex fetch hardware; the uniform
// restores their mesh-local ranges with multiply/add operations.
struct TexturedDecode {
    position_min: vec4<f32>,
    position_extent: vec4<f32>,
    uv: vec4<f32>,
};
@group(1) @binding(7) var<uniform> textured_decode: TexturedDecode;
struct TexturedIn {
    @location(0) position: vec4<f32>,
    @location(1) normal: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) occlusion_sway: vec2<f32>,
    @location(4) uv: vec2<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
    @location(9) tint: vec4<f32>,
};
fn textured_in(v: TexturedIn) -> MeshVertex {
    return MeshVertex(
        v.position.xyz * textured_decode.position_extent.xyz + textured_decode.position_min.xyz,
        octahedral_decode(v.normal), srgb_decode(v.color.rgb), v.occlusion_sway,
        vec3<f32>(v.uv * textured_decode.uv.zw + textured_decode.uv.xy, 0.0),
        v.m0, v.m1, v.m2, v.m3, v.tint,
    );
}
// A layered scan's vertex (`vs_layered`): rigid, its occlusion in the position's fourth component
// (unorm16), its overlay's coordinates where a textured vertex's occlusion and sway are.
fn layered_in(v: TexturedIn) -> MeshVertex {
    return MeshVertex(
        v.position.xyz * textured_decode.position_extent.xyz + textured_decode.position_min.xyz,
        octahedral_decode(v.normal), srgb_decode(v.color.rgb), vec2<f32>(v.position.w, 0.0),
        vec3<f32>(v.uv * textured_decode.uv.zw + textured_decode.uv.xy, 0.0),
        v.m0, v.m1, v.m2, v.m3, v.tint,
    );
}

struct MergedIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec2<f32>,
    // rgb: linear colour; a: occlusion
    @location(2) color: vec4<f32>,
    // xyz: params; w: gloss
    @location(4) params: vec4<f32>,
};
fn merged_in(v: MergedIn) -> MergedVertex {
    return MergedVertex(v.position, octahedral_decode(v.normal), v.color.rgb, vec2<f32>(v.color.a, v.params.w), v.params.xyz);
}

struct MergedPlainIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec2<f32>,
    // rgb: linear colour; a unused
    @location(2) color: vec4<f32>,
    @location(3) occlusion_gloss: vec2<f32>,
};
fn merged_plain_in(v: MergedPlainIn) -> MergedVertex {
    return MergedVertex(v.position, octahedral_decode(v.normal), v.color.rgb, v.occlusion_gloss, vec3<f32>(0.0));
}

struct BuiltIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec2<f32>,
    // rgb: sRGB; a unused
    @location(2) color: vec4<f32>,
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
    return BuiltVertex(
        v.position, octahedral_decode(v.normal), srgb_decode(v.color.rgb), v.frame, v.edges, v.surface, v.codes,
        v.m0, v.m1, v.m2, v.m3, v.tint,
    );
}

// A shattered mesh's own vertex (static_mesh/shatter.wgsl): a mesh's, or a building's, without
// an instance (its fragment and its object's launch come beside it).
struct ShatterMeshIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec2<f32>,
    // rgb: sRGB; a unused
    @location(2) color: vec4<f32>,
    @location(3) occlusion_sway: vec2<f32>,
    @location(4) params: vec3<f32>,
};
fn shatter_mesh_in(v: ShatterMeshIn) -> MeshVertex {
    let none = vec4<f32>(0.0);
    return MeshVertex(
        v.position, octahedral_decode(v.normal), srgb_decode(v.color.rgb), v.occlusion_sway, v.params,
        none, none, none, none, vec4<f32>(1.0),
    );
}

struct ShatterBuiltIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec2<f32>,
    // rgb: sRGB; a unused
    @location(2) color: vec4<f32>,
    @location(3) frame: vec2<f32>,
    @location(4) edges: vec4<f32>,
    @location(5) surface: vec3<f32>,
    @location(6) codes: vec3<u32>,
};
fn shatter_built_in(v: ShatterBuiltIn) -> BuiltVertex {
    let none = vec4<f32>(0.0);
    return BuiltVertex(
        v.position, octahedral_decode(v.normal), srgb_decode(v.color.rgb), v.frame, v.edges, v.surface, v.codes,
        none, none, none, none, vec4<f32>(1.0),
    );
}
