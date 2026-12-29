// The scene's depth as the tags pass reads it (effects/tags.blood), multisampled.
@group(3) @binding(0) var tag_depth: texture_depth_multisampled_2d;

// The scene's depth at `pixel`: its nearest sample's (reversed: nearer is larger), so whatever
// covers any of the pixel in front hides what is behind it there.
fn tag_scene_depth(pixel: vec2<i32>) -> f32 {
    var nearest = textureLoad(tag_depth, pixel, 0);
    for (var s = 1u; s < textureNumSamples(tag_depth); s = s + 1u) {
        nearest = max(nearest, textureLoad(tag_depth, pixel, i32(s)));
    }
    return nearest;
}
