// The scene's depth as the distortions read it (effects/soft_targets.blood), single-sampled.
@group(2) @binding(0) var distort_depth: texture_depth_2d;

// The scene's view depth at `pixel`.
fn vfx_scene_depth(pixel: vec2<f32>) -> f32 {
    return vfx_view_depth(textureLoad(distort_depth, vec2<i32>(pixel), 0));
}
