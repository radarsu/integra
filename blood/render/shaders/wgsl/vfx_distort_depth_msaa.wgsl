// The scene's depth as the distortions read it (effects/soft_targets.blood), multisampled.
@group(2) @binding(0) var distort_depth: texture_depth_multisampled_2d;

// The scene's view depth at `pixel`: its nearest sample's, so whatever covers any of the pixel
// stands in front of what is behind it.
fn vfx_scene_depth(pixel: vec2<f32>) -> f32 {
    let at = vec2<i32>(pixel);
    var nearest = vfx_view_depth(textureLoad(distort_depth, at, 0));
    for (var s = 1u; s < textureNumSamples(distort_depth); s = s + 1u) {
        nearest = min(nearest, vfx_view_depth(textureLoad(distort_depth, at, i32(s))));
    }
    return nearest;
}
