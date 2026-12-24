// The scenes of `bench.blood` and `../theirs`.
struct Out { @builtin(position) position: vec4f, @location(0) uv: vec2f }
@group(0) @binding(0) var<uniform> frame: vec4f;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var picture_sampler: sampler;
@group(1) @binding(0) var<uniform> each: vec4f;
override tint: f32 = 1.0;
@vertex
fn placed(@location(0) corner: vec2f) -> Out {
    return Out(vec4f(corner * each.zw + each.xy, 0.0, frame.y), corner);
}
@vertex
fn instanced(@location(0) corner: vec2f, @location(1) place: vec4f) -> Out {
    return Out(vec4f(corner * place.zw + place.xy, 0.0, frame.y), corner);
}
@fragment
fn shade(in: Out) -> @location(0) vec4f {
    return textureSample(picture, picture_sampler, in.uv) * vec4f(tint, tint, frame.z, 1.0);
}
