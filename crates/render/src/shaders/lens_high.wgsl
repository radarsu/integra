// The lens at `High`: the eye's adaptation, metered from the scene by `exposure.wgsl` (a 1×1
// target holding the correction over the grade's own exposure, as a factor), and the look baked
// into a 3D table by the same module.

@group(1) @binding(0) var adapted: texture_2d<f32>;
@group(1) @binding(1) var look_table: texture_3d<f32>;
@group(1) @binding(2) var local_grid: texture_3d<f32>;

fn exposure_correction() -> f32 {
    return textureLoad(adapted, vec2<i32>(0, 0), 0).r;
}

// `light` exposed as the part of the picture it belongs to asks for (`Settings::local_exposure`):
// the shade lifted and the sky held back towards the picture's mean, by `post.local`'s shares of
// how far off it they are, by the luminance round `uv` of what is about as bright (the bilateral
// grid `cs_local` laid out), so nothing glows round an edge and what is within a surface keeps its
// contrast.
fn local_exposure(light: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    if (post.local.x + post.local.y <= 0.0) {
        return light;
    }
    let own = log2(max(luma(light) * post.a.x, 1e-6));
    let levels = f32(textureDimensions(local_grid).z);
    let level = clamp((own - post.local.z) / post.local.w, 0.0, 1.0);
    let seen = textureSampleLevel(local_grid, linear_sampler, vec3<f32>(uv, (level * (levels - 1.0) + 0.5) / levels), 0.0).rg;
    let base = (seen.x + own * 0.02) / (seen.y + 0.02);
    let off = textureLoad(adapted, vec2<i32>(0, 0), 0).g - base;
    let ev = off * select(post.local.y, post.local.x, off > 0.0);
    // (Never more than two stops either way.)
    return light * exp2(ev / (1.0 + abs(ev) * 0.25));
}

fn look(sigmoid: vec3<f32>) -> vec3<f32> {
    let n = f32(textureDimensions(look_table).x);
    let at = (clamp(sigmoid, vec3<f32>(0.0), vec3<f32>(1.0)) * (n - 1.0) + 0.5) / n;
    return textureSampleLevel(look_table, linear_sampler, at, 0.0).rgb;
}
