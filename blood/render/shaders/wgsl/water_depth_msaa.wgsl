// The scene's depth as the water's depth pass reads it (light/water.blood): multisampled.
@group(0) @binding(1) var scene_depth: texture_depth_multisampled_2d;
// Each pixel's farthest sample, 1 / view depth.
@group(0) @binding(5) var farthest: texture_storage_2d<r32float, write>;

// The scene's 1 / view depth at pixel `id` (water_hiz.wgsl's `depth_k`): its nearest sample into
// the pyramid's finest level, and its farthest into `farthest`. A reflected ray meets whatever
// covers any of a pixel (the scene's copy holds the pixel's light, blended over its samples),
// so foliage and thin posts stay whole in the water. Where something thin stands before the water
// over part of a pixel (a blade of grass, a reed, the edge of a post), the water shows in the rest
// of it, and is shaded by what lies under it: the blade's depth would make it shore (foam) or
// hide it from the trace (the sky's light in its place).
fn store_depth(id: vec2<u32>) {
    let at = vec2<i32>(id);
    var near = depth_k(textureLoad(scene_depth, at, 0), id);
    var far = near;
    for (var s = 1u; s < textureNumSamples(scene_depth); s = s + 1u) {
        let k = depth_k(textureLoad(scene_depth, at, i32(s)), id);
        near = max(near, k);
        far = min(far, k);
    }
    textureStore(hiz_first, at, vec4<f32>(near, 0.0, 0.0, 0.0));
    textureStore(farthest, at, vec4<f32>(far, 0.0, 0.0, 0.0));
}
