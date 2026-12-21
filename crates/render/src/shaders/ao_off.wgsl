// Neither ambient occlusion nor contact shadows: nothing occludes, and no prepass depth is
// known (`prepass_depth` is never read then: callers check `scene.params.x` first).

fn screen_ao(pixel: vec2<f32>, depth: f32) -> f32 {
    return 1.0;
}

fn surface_occlusion(pixel: vec2<f32>, depth: f32) -> vec2<f32> {
    return vec2<f32>(1.0);
}

fn prepass_depth(pixel: vec2<f32>) -> f32 {
    return 0.0;
}

fn soft_fade(pixel: vec2<f32>, depth: f32, softness: f32) -> f32 {
    return 1.0;
}
