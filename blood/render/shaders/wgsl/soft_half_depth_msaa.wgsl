// The scene's depth as soft_half.wgsl reads it, multisampled: a pixel's farthest sample (what a
// sprite behind it may show through) and its nearest (what covers any of it).
@group(0) @binding(1) var half_scene_depth: texture_depth_multisampled_2d;

fn scene_farthest(pixel: vec2<i32>) -> f32 {
    var depth = textureLoad(half_scene_depth, pixel, 0);
    var far = half_view_depth(depth);
    for (var s = 1u; s < textureNumSamples(half_scene_depth); s = s + 1u) {
        let d = textureLoad(half_scene_depth, pixel, i32(s));
        let v = half_view_depth(d);
        if (v > far) {
            far = v;
            depth = d;
        }
    }
    return depth;
}

fn scene_nearest(pixel: vec2<i32>) -> f32 {
    var depth = textureLoad(half_scene_depth, pixel, 0);
    var near = half_view_depth(depth);
    for (var s = 1u; s < textureNumSamples(half_scene_depth); s = s + 1u) {
        let d = textureLoad(half_scene_depth, pixel, i32(s));
        let v = half_view_depth(d);
        if (v < near) {
            near = v;
            depth = d;
        }
    }
    return depth;
}
