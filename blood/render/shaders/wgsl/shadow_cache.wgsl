// The shadow cache (light/shadow_cache.blood): a tile of a shadow atlas restored from the cached static
// layer, or cleared to the far plane, within the scissor rectangle the pass sets.

// The cached depth, read as plain floats (every backend can load those, WebGL2's included).
@group(0) @binding(0) var cached: texture_2d<f32>;

// A triangle over the whole viewport.
fn full_triangle(index: u32, depth: f32) -> vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, depth, 1.0);
}

@vertex
fn vs_tile(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    return full_triangle(index, 0.0);
}

// The far plane (shadow maps keep the standard depth convention): the tile cleared, with no
// fragment shader.
@vertex
fn vs_far(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    return full_triangle(index, 1.0);
}

// The cached depth at this texel: both atlases share their layout, so the texel is the same.
@fragment
fn fs_restore(@builtin(position) at: vec4<f32>) -> @builtin(frag_depth) f32 {
    return textureLoad(cached, vec2<i32>(at.xy), 0).r;
}
