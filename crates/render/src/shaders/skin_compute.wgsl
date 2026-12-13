// Models skinned once a frame by the compute pass (`High`, `Settings::compute_skinning`;
// skin_pass.wgsl): every pass reads the skinned vertex back, from this draw's run of them
// (`draw.params.w` on, indexed by the vertex's index in its model, base vertex included).

@group(1) @binding(1) var<storage, read> skinned_vertices: array<vec4<f32>>;

fn skinned(v: VertexIn, index: u32) -> Skinned {
    // What the cloth simulation posed comes in its own buffer, indexed from its own start.
    if (is_posed_cloth(v)) {
        return posed_cloth(v);
    }
    let at = (u32(draw.params.w) + index) * 3u;
    let a = skinned_vertices[at];
    let b = skinned_vertices[at + 1u];
    let c = skinned_vertices[at + 2u];
    var out: Skinned;
    out.position = a.xyz;
    out.normal = vec3<f32>(a.w, b.x, b.y);
    out.tangent = vec3<f32>(b.z, b.w, c.x);
    out.up = c.yzw;
    return out;
}
