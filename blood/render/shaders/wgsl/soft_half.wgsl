// Soft sprites at half resolution (effects/soft_targets.blood, `Settings.vfx_resolution`): the scene's
// depth brought to half resolution, and what was drawn there laid back over the scene. Followed by the
// scene depth's reader (soft_half_depth.wgsl, or soft_half_depth_msaa.wgsl).

struct HalfView {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    eye: vec4<f32>,
    // x, y: the scene's size in pixels
    viewport: vec4<f32>,
    subject: vec4<f32>,
    // y, z: a depth d is at view depth y / (d + z)
    wind: vec4<f32>,
};

@group(0) @binding(0) var<uniform> half_view: HalfView;
@group(0) @binding(2) var half_depth: texture_2d<f32>;
@group(0) @binding(3) var half_colour: texture_2d<f32>;

// The view depth of a depth read back (the projection's own: no depth convention assumed).
fn half_view_depth(depth: f32) -> f32 {
    return half_view.wind.y / (depth + half_view.wind.z);
}

struct HalfOut {
    @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_half(@builtin(vertex_index) index: u32) -> HalfOut {
    var out: HalfOut;
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    out.clip = vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
    return out;
}

// The farthest of the scene's depths under a half-resolution texel (its 2×2 pixels, and their
// samples): what a sprite behind an edge is tested against, so it is drawn wherever any of the
// texel shows something behind it.
@fragment
fn fs_half_depth(in: HalfOut) -> @builtin(frag_depth) f32 {
    let size = vec2<i32>(half_view.viewport.xy);
    let base = vec2<i32>(in.clip.xy) * 2;
    var far = scene_farthest(min(base, size - 1));
    var far_view = half_view_depth(far);
    for (var i = 1; i < 4; i = i + 1) {
        let at = min(base + vec2<i32>(i % 2, i / 2), size - 1);
        let d = scene_farthest(at);
        let v = half_view_depth(d);
        if (v > far_view) {
            far = d;
            far_view = v;
        }
    }
    return far;
}

// What the half-resolution sprites lay over a pixel of the scene: the four texels round it,
// bilinear among those whose depth is near the pixel's own; where none is near, the nearest in
// depth. Premultiplied, laid over what is there.
@fragment
fn fs_half_composite(in: HalfOut) -> @location(0) vec4<f32> {
    let pixel = in.clip.xy;
    let own = half_view_depth(scene_nearest(vec2<i32>(pixel)));
    let size = vec2<i32>(textureDimensions(half_colour));
    let p = pixel * 0.5 - 0.5;
    let base = vec2<i32>(floor(p));
    let f = p - floor(p);
    let tolerance = 0.05 * own + 0.05;
    var sum = vec4<f32>(0.0);
    var weight = 0.0;
    var nearest = vec4<f32>(0.0);
    var nearest_gap = 1e30;
    for (var j = 0; j < 4; j = j + 1) {
        let o = vec2<i32>(j % 2, j / 2);
        let at = clamp(base + o, vec2<i32>(0), size - 1);
        let colour = textureLoad(half_colour, at, 0);
        let gap = abs(half_view_depth(textureLoad(half_depth, at, 0).r) - own);
        let bilinear = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        let w = (bilinear + 0.001) * max(0.0, 1.0 - gap / tolerance);
        sum = sum + colour * w;
        weight = weight + w;
        if (gap < nearest_gap) {
            nearest_gap = gap;
            nearest = colour;
        }
    }
    return select(nearest, sum / weight, weight > 1e-4);
}
