// An impostor's atlas levels (impostor.rs), `High` only: each level from the one below, both
// textures at once, a 2×2 box weighted by coverage (so the empty texels round a silhouette do
// not darken it) with coverage itself averaged.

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
    var albedo = vec4<f32>(0.0);
    var detail = vec4<f32>(0.0);
    var coverage = 0.0;
    for (var k = 0; k < 4; k++) {
        let p = at + vec2<i32>(k & 1, k >> 1);
        let a = textureLoad(below_albedo, p, 0);
        let d = textureLoad(below_detail, p, 0);
        albedo += vec4<f32>(a.rgb * a.a, a.a);
        detail += d * a.a;
        coverage += a.a;
    }
    var out: Level;
    out.albedo = vec4<f32>(albedo.rgb / max(coverage, 1e-4), albedo.a * 0.25);
    out.detail = detail / max(coverage, 1e-4);
    return out;
}
