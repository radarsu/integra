// The lens at `High`: the eye's adaptation, metered from the scene by `exposure.wgsl` (a 1×1
// target holding the correction over the grade's own exposure, as a factor), and the look baked
// into a 3D table by the same module.

@group(1) @binding(0) var adapted: texture_2d<f32>;
@group(1) @binding(1) var look_table: texture_3d<f32>;

fn exposure_correction() -> f32 {
    return textureLoad(adapted, vec2<i32>(0, 0), 0).r;
}

fn look(sigmoid: vec3<f32>) -> vec3<f32> {
    let n = f32(textureDimensions(look_table).x);
    let at = (clamp(sigmoid, vec3<f32>(0.0), vec3<f32>(1.0)) * (n - 1.0) + 0.5) / n;
    return textureSampleLevel(look_table, linear_sampler, at, 0.0).rgb;
}
