// Screen-space ambient occlusion and contact shadows from the half-resolution prepass, while
// either is on (`Settings::ambient_occlusion`, `Settings::contact_shadows`).

// `occlusion_texel(at)` is r: occlusion, g: the prepass's view depth, b: contact shadow, as the AO
// blur writes them, out of `occlusion_size()` texels: read from what binding 4 holds with the light on
// screen (screen_light.wgsl) or without it (screen_light_off.wgsl).

// Screen-space AO at `pixel` (full-resolution fragment coordinates), upsampled from the
// half-resolution AO target with depth-aware weights so it does not bleed over silhouettes.
fn screen_ao(pixel: vec2<f32>, depth: f32) -> f32 {
    if (scene.params.x < 0.5) {
        return 1.0;
    }
    return mix(1.0, screen_occlusion(pixel, depth).x, scene.params.y);
}

// Opaque surfaces need both channels at the same point. Share the four depth-weighted
// texture reads, keeping the AO intensity and contact switch independent.
fn surface_occlusion(pixel: vec2<f32>, depth: f32) -> vec2<f32> {
    if (scene.params.x < 0.5 && scene.look.y < 0.5) {
        return vec2<f32>(1.0);
    }
    let o = screen_occlusion(pixel, depth);
    return vec2<f32>(
        select(1.0, mix(1.0, o.x, scene.params.y), scene.params.x >= 0.5),
        select(1.0, o.y, scene.look.y >= 0.5),
    );
}

// The half-resolution occlusion target at `pixel`, depth-aware: ambient occlusion, contact shadows.
fn screen_occlusion(pixel: vec2<f32>, depth: f32) -> vec2<f32> {
    let size = occlusion_size();
    let p = pixel * 0.5 - 0.5;
    let base = vec2<i32>(floor(p));
    let f = p - floor(p);
    var sum = vec2<f32>(0.0);
    var weight = 0.0;
    for (var j = 0; j < 4; j = j + 1) {
        let o = vec2<i32>(j % 2, j / 2);
        let t = occlusion_texel(clamp(base + o, vec2<i32>(0), size - 1));
        let bilinear = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        let w = (bilinear + 0.001) * max(0.0, 1.0 - abs(t.g - depth) / (0.05 * depth + 0.05));
        sum = sum + t.rb * w;
        weight = weight + w;
    }
    return select(vec2<f32>(1.0), sum / weight, weight > 0.0001);
}

// The prepass's view depth at `pixel` (fragment coordinates in the view's own viewport: the
// scene's, or the soft sprites' drawn at half resolution), metres.
fn prepass_depth(pixel: vec2<f32>) -> f32 {
    let size = occlusion_size();
    let at = clamp(vec2<i32>(pixel / view.viewport.xy * vec2<f32>(size)), vec2<i32>(0), size - 1);
    return occlusion_texel(at).g;
}

// How much of a soft sprite shows at `pixel` where it meets what stands behind it: 0 where it
// touches the prepass's surface, all of it `softness` metres in front of it, and faded in from the
// camera too so nothing pops out of the near plane. `depth` is the sprite's own view depth there.
// All of it while no prepass depth is known this frame (`scene.params.x`), or `softness` is 0.
fn soft_fade(pixel: vec2<f32>, depth: f32, softness: f32) -> f32 {
    if (scene.params.x < 0.5 || softness <= 0.0) {
        return 1.0;
    }
    let behind = prepass_depth(pixel);
    let near = smoothstep(0.15, 0.6, depth);
    return clamp((behind - depth) / max(softness, 0.05), 0.0, 1.0) * near;
}
