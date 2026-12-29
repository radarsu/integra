// An impostor's atlas levels (meshes/impostor.blood): each level from the one below, both textures at once,
// a 2×2 box. Both are empty where no prop is, so their means are weighed by coverage as they stand
// (impostor.wgsl divides by it).

@group(0) @binding(0) var below_albedo: texture_2d<f32>;
@group(0) @binding(1) var below_detail: texture_2d<f32>;

struct Level {
    @location(0) albedo: vec4<f32>,
    @location(1) detail: vec4<f32>,
};

@vertex
fn vs_level(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_level(@builtin(position) pixel: vec4<f32>) -> Level {
    let at = vec2<i32>(pixel.xy) * 2;
    var out: Level;
    for (var k = 0; k < 4; k++) {
        let p = at + vec2<i32>(k & 1, k >> 1);
        out.albedo += textureLoad(below_albedo, p, 0) * 0.25;
        out.detail += textureLoad(below_detail, p, 0) * 0.25;
    }
    return out;
}
