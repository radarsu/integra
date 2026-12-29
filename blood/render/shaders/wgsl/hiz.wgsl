// The depth pyramid GPU culling tests the camera's view against (meshes/gpu_cull.blood, cull.wgsl), `High`
// only: per texel the farthest view depth (metres) of what the prepass drew under it.

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var level_out: texture_storage_2d<r32float, write>;

// Level 0: the prepass's view depth (its alpha).
@compute @workgroup_size(8, 8)
fn cs_hiz_first(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(level_out);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    textureStore(level_out, id.xy, vec4<f32>(textureLoad(source, id.xy, 0).a, 0.0, 0.0, 0.0));
}

// Each further level: the farthest of the texels below it (a level is half the one below,
// rounded down, so the last texel of an odd row takes three).
@compute @workgroup_size(8, 8)
fn cs_hiz_down(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(level_out);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let below = textureDimensions(source, 0);
    let wide = select(2u, 3u, id.x + 1u == size.x && (below.x & 1u) == 1u);
    let tall = select(2u, 3u, id.y + 1u == size.y && (below.y & 1u) == 1u);
    var far = 0.0;
    for (var y = 0u; y < tall; y++) {
        for (var x = 0u; x < wide; x++) {
            let p = min(id.xy * 2u + vec2<u32>(x, y), below - 1u);
            far = max(far, textureLoad(source, p, 0).r);
        }
    }
    textureStore(level_out, id.xy, vec4<f32>(far, 0.0, 0.0, 0.0));
}
