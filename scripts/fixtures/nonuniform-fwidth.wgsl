// The bug class check-wgsl.mjs exists for: valid for naga, refused by browsers' WebGPU (Tint),
// because a derivative is taken under a branch on a varying (non-uniform control flow).
// guides.wgsl shipped this once (fixed in 7228b23) and the browser drew a black screen.

@fragment
fn fs_main(@location(0) field: f32) -> @location(0) vec4<f32> {
    var edge = 0.0;
    if field > 0.5 {
        edge = fwidth(field);
    }
    return vec4<f32>(edge, 0.0, 0.0, 1.0);
}
