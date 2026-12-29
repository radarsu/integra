// The map's ground read from what was baked of it (light/ground.blood, land_bake.wgsl): a stack of
// square windows round the eye, each level's texel twice the last's. Follows static_mesh.wgsl.

const LAND_TEXEL: f32 = 0.01;
const LAND_LEVELS: i32 = 9;
// The levels in the near layers (the finest), and a layer's side in texels.
const LAND_NEAR: i32 = 3;
const LAND_NEAR_SIDE: f32 = 2048.0;
const LAND_FAR_SIDE: f32 = 1024.0;
// Steeper than this (the normal's y) a face is worked out: seen from above, too few texels cross it.
const LAND_STEEPEST: f32 = 0.45;
// The share of a window over which a level gives way to the next at its edge.
const LAND_EDGE: f32 = 0.06;

struct LandWindows {
    // Per level, what may be read of it: world x, z from xy to zw (none where xy is over zw).
    readable: array<vec4<f32>, LAND_LEVELS>,
};
@group(1) @binding(0) var<uniform> land_windows: LandWindows;
@group(1) @binding(1) var land_near_base: texture_2d_array<f32>;
@group(1) @binding(2) var land_near_form: texture_2d_array<f32>;
@group(1) @binding(3) var land_far_base: texture_2d_array<f32>;
@group(1) @binding(4) var land_far_form: texture_2d_array<f32>;
@group(1) @binding(5) var land_sampler: sampler;

struct LandTexel {
    base: vec4<f32>,
    form: vec4<f32>,
};

fn land_texel(level: i32) -> f32 {
    return LAND_TEXEL * exp2(f32(level));
}

fn land_read(level: i32, at: vec2<f32>) -> LandTexel {
    var t: LandTexel;
    if (level < LAND_NEAR) {
        let uv = at / (land_texel(level) * LAND_NEAR_SIDE);
        t.base = textureSampleLevel(land_near_base, land_sampler, uv, level, 0.0);
        t.form = textureSampleLevel(land_near_form, land_sampler, uv, level, 0.0);
    } else {
        let uv = at / (land_texel(level) * LAND_FAR_SIDE);
        t.base = textureSampleLevel(land_far_base, land_sampler, uv, level - LAND_NEAR, 0.0);
        t.form = textureSampleLevel(land_far_form, land_sampler, uv, level - LAND_NEAR, 0.0);
    }
    return t;
}

// How far `at` is inside what may be read of `level`: 0 at its edge or outside, 1 well inside.
fn land_inside(level: i32, at: vec2<f32>) -> f32 {
    let w = land_windows.readable[level];
    let from_edge = min(at - w.xy, w.zw - at);
    let across = max(max(w.z - w.x, w.w - w.y), 1e-3);
    return clamp(min(from_edge.x, from_edge.y) / (across * LAND_EDGE), 0.0, 1.0);
}

// The ground at `at` as baked, between `level` and the next: read only where a window holds it.
fn land_material(level: f32, at: vec2<f32>) -> GroundMaterial {
    let fine = i32(level);
    let coarse = min(fine + 1, LAND_LEVELS - 1);
    // Towards the edge of the finer window, and past it, the coarser one's.
    var k = max(fract(level), 1.0 - land_inside(fine, at));
    if (land_inside(coarse, at) <= 0.0) {
        k = 0.0;
    }
    var t: LandTexel;
    if (k < 1.0) {
        t = land_read(fine, at);
    }
    if (k > 0.0) {
        let next = land_read(coarse, at);
        t.base = mix(t.base, next.base, k);
        t.form = mix(t.form, next.form, k);
    }
    let lean = t.form.xy * 2.0 - 1.0;
    let n = normalize(vec3<f32>(lean.x, sqrt(max(1.0 - dot(lean, lean), 0.0)), lean.y));
    return GroundMaterial(t.base.rgb * t.base.rgb, n, t.form.z, t.form.w, t.base.a);
}

@fragment
fn fs_land(in: MeshOut) -> @location(0) vec4<f32> {
    let geometric = normalize(in.normal);
    let p = in.world;
    let footprint = max(length(fwidth(p)) * output_pixel(), 1e-4);
    let glossed = specular_aa(geometric, 0.9) - 0.9;
    // The level whose texel is as large as the pixel is on the ground (`footprint` is that times
    // about the square root of two), and half a level finer, for what filtering softens.
    let level = min(log2(footprint * geometric.y / (2.0 * LAND_TEXEL)), f32(LAND_LEVELS - 1));
    var baked = in.glow < 0.0 && level >= 0.0 && geometric.y > LAND_STEEPEST;
    if (baked) {
        let fine = i32(level);
        baked = max(land_inside(fine, p.xz), land_inside(min(fine + 1, LAND_LEVELS - 1), p.xz)) > 0.0;
    }
    var m: GroundMaterial;
    if (baked) {
        m = land_material(level, p.xz);
    } else {
        m = ground_material(p, geometric, in.color, in.params, footprint);
    }
    // Lit after the branches meet: a browser takes no derivative inside one.
    let s = standing_water(ground_shown(in, geometric, footprint, glossed, m), p);
    return finish_weathered(s, p, in.clip.xy, 1.0, 1.0);
}
