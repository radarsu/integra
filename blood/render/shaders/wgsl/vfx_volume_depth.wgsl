// The depth a volume stops at (effects/volumes.blood): the half-resolution target's, where it is marched.
@group(3) @binding(0) var volume_depth: texture_depth_2d;

// The view depth of what stands at `pixel`.
fn volume_scene_depth(pixel: vec2<f32>) -> f32 {
    return volume_view_depth(textureLoad(volume_depth, vec2<i32>(pixel), 0));
}
