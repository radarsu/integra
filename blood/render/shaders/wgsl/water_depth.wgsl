// The scene's depth as the water's depth pass reads it (light/water.blood): single-sampled.
@group(0) @binding(1) var scene_depth: texture_depth_2d;

// The scene's 1 / view depth at pixel `id` into the pyramid's finest level (water_hiz.wgsl's
// `depth_k`), which the water also reads as what lies under it.
fn store_depth(id: vec2<u32>) {
    let k = depth_k(textureLoad(scene_depth, vec2<i32>(id), 0), id);
    textureStore(hiz_first, vec2<i32>(id), vec4<f32>(k, 0.0, 0.0, 0.0));
}
