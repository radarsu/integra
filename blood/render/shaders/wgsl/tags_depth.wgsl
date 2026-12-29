// The scene's depth as the tags pass reads it (effects/tags.blood), single-sampled.
@group(3) @binding(0) var tag_depth: texture_depth_2d;

// The scene's depth at `pixel` (reversed: nearer is larger).
fn tag_scene_depth(pixel: vec2<i32>) -> f32 {
    return textureLoad(tag_depth, pixel, 0);
}
