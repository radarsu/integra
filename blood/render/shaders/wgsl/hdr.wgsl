// The scene's HDR storage, read back (and, for passes that write the scene's light again, such as
// depth of field, written): the scene target holds light tone-mapped reversibly (`encode_hdr` in
// common.wgsl), so bright edges resolve cleanly under multisampling.

// Inverse of `encode_hdr` (common.wgsl). What the scene shaders write is finite, but blending
// (water) and the multisample resolve combine it on the way in: anything not finite is dropped
// here too, where bloom would otherwise spread one pixel of it into a black block.
fn decode_hdr(stored: vec3<f32>) -> vec3<f32> {
    if (FLAT) {
        // The Flat path's scene is the display already, graded (`encode_hdr`).
        return clamp(stored, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let special = (bitcast<vec3<u32>>(stored) & vec3<u32>(0x7f800000u)) == vec3<u32>(0x7f800000u);
    let e = max(select(stored, vec3<f32>(0.0), special), vec3<f32>(0.0));
    let m = min(max(e.r, max(e.g, e.b)), 0.9995);
    return e / (1.0 - m);
}

// `encode_hdr` of common.wgsl, for light that has already been through `decode_hdr` (finite, not
// negative).
fn reencode_hdr(light: vec3<f32>) -> vec4<f32> {
    let m = max(light.r, max(light.g, light.b));
    return vec4<f32>(light / (1.0 + m), 1.0);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}
