struct Out { @builtin(position) position: vec4f, @location(0) color: vec4f }

// ig.gpu's own page: two tiles, and a picture shown.
@vertex
fn tile(@location(0) corner: vec2f, @location(1) offset: vec2f, @location(2) color: vec4f) -> Out {
    return Out(vec4f(corner + offset, 0.5, 1.0), color);
}
@fragment
fn flat_color(in: Out) -> @location(0) vec4f { return in.color; }

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;
@vertex
fn cover(@builtin(vertex_index) i: u32) -> Out {
    let at = vec2f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0);
    return Out(vec4f(at, 0.0, 1.0), vec4f(at * vec2f(0.5, -0.5) + 0.5, 0.0, 1.0));
}
@fragment
fn sampled(in: Out) -> @location(0) vec4f { return textureSample(picture, picture_sampler, in.color.xy); }

// Squares placed by the number of their instance.
@vertex
fn numbered(@location(0) corner: vec2f, @location(1) color: vec4f, @builtin(instance_index) i: u32) -> Out {
    let cell = vec2f(f32(i % 4u), f32(i / 4u));
    return Out(vec4f((corner + cell) * 0.5 - 1.0, f32(i) / 16.0, 1.0), color);
}

// The same, by a uniform for all and one for each.
struct Each { at: vec4f, color: vec4f }
@group(0) @binding(0) var<uniform> shared_tint: vec4f;
@group(1) @binding(0) var<uniform> each: Each;
@vertex
fn placed(@location(0) corner: vec2f) -> Out {
    return Out(vec4f(corner * each.at.zw + each.at.xy, 0.5, 1.0), each.color * shared_tint);
}

// Every other kind of texture.
@group(0) @binding(0) var faces: texture_cube<f32>;
@fragment
fn cube(in: Out) -> @location(0) vec4f {
    let at = in.color.xy * vec2f(3.0, 2.0);
    let face = u32(at.x) + 3u * u32(at.y);
    let uv = fract(at) * 2.0 - 1.0;
    var directions = array<vec3f, 6>(
        vec3f(1.0, -uv.y, -uv.x), vec3f(-1.0, -uv.y, uv.x), vec3f(uv.x, 1.0, uv.y),
        vec3f(uv.x, -1.0, -uv.y), vec3f(uv.x, -uv.y, 1.0), vec3f(-uv.x, -uv.y, -1.0),
    );
    return textureSampleLevel(faces, picture_sampler, directions[face], 0.0);
}
@group(0) @binding(0) var layers: texture_2d_array<f32>;
@fragment
fn layered(in: Out) -> @location(0) vec4f {
    return textureSampleLevel(layers, picture_sampler, in.color.xy, i32(in.color.x * 3.0), 0.0);
}
@group(0) @binding(0) var volume: texture_3d<f32>;
@fragment
fn deep(in: Out) -> @location(0) vec4f {
    return textureSampleLevel(volume, picture_sampler, vec3f(in.color.xy, in.color.x), 0.0);
}
@fragment
fn mipped(in: Out) -> @location(0) vec4f {
    return textureSampleLevel(picture, picture_sampler, in.color.xy, floor(in.color.x * 4.0));
}
@group(0) @binding(0) var shadow: texture_depth_2d;
@group(0) @binding(1) var shadow_sampler: sampler_comparison;
@fragment
fn depths(in: Out) -> @location(0) vec4f {
    return vec4f(textureLoad(shadow, vec2u(in.color.xy * 64.0), 0), 0.0, 0.0, 1.0);
}
@fragment
fn lit(in: Out) -> @location(0) vec4f {
    return vec4f(textureSampleCompareLevel(shadow, shadow_sampler, in.color.xy, 0.3), 0.0, 0.0, 1.0);
}
@fragment
fn fetched(in: Out) -> @location(0) vec4f {
    let size = vec2f(textureDimensions(picture));
    return textureLoad(picture, vec2u(in.color.xy * size), 0);
}
@group(0) @binding(0) var whole: texture_2d<u32>;
@group(0) @binding(1) var second: texture_2d<f32>;
@fragment
fn joined(in: Out) -> @location(0) vec4f {
    let at = vec2u(in.color.xy * 64.0);
    return vec4f(vec4f(textureLoad(whole, at, 0)).xy / 255.0, textureLoad(second, at, 0).zw);
}
struct Two { @location(0) whole: vec4u, @location(1) color: vec4f }
@fragment
fn two(in: Out) -> Two { return Two(vec4u(in.color * 200.0), in.color); }

// Vertex attributes of many formats.
struct Formats {
    @location(0) corner: vec2f, @location(1) bytes: vec4f, @location(2) shorts: vec2f, @location(3) halves: vec2f,
    @location(4) tens: vec4f, @location(5) numbers: vec2u, @location(6) integers: vec4i,
}
@vertex
fn formatted(in: Formats, @builtin(instance_index) i: u32) -> Out {
    let x = f32(i) * 0.5 - 1.0;
    var color = in.bytes;
    if (i == 1u) { color = vec4f(in.shorts * 0.5 + 0.5, in.halves.x, 1.0); }
    if (i == 2u) { color = in.tens; }
    if (i == 3u) { color = vec4f(vec2f(in.numbers) / 1000.0, vec2f(in.integers.xy) / -100.0); }
    return Out(vec4f(in.corner * vec2f(0.5, 2.0) + vec2f(x, -1.0), 0.0, 1.0), color);
}

override shade: f32 = 1.0;
@fragment
fn shaded(in: Out) -> @location(0) vec4f { return vec4f(in.color.rgb * shade, in.color.a); }
