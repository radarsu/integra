// The scene's depth as soft_half.wgsl reads it, single-sampled (as an unfilterable float
// texture: what WebGL2 can read a depth texture as).
@group(0) @binding(1) var half_scene_depth: texture_2d<f32>;

fn scene_farthest(pixel: vec2<i32>) -> f32 {
    return textureLoad(half_scene_depth, pixel, 0).r;
}

fn scene_nearest(pixel: vec2<i32>) -> f32 {
    return textureLoad(half_scene_depth, pixel, 0).r;
}
