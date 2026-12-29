// The sun's cascaded shadow maps (light/shadows.blood), while `Settings.shadows` is on.

@group(0) @binding(2) var shadow_map: texture_depth_2d;

// What cascade `c` lets through to `world`, its edges filtered as every shadow's are or, for a
// surface facing `n` (`surface`), as the settings have it (`surface_shadow`: shadows_soft.wgsl,
// shadows_hard.wgsl).
fn cascade_lookup(c: i32, world: vec3<f32>, n: vec3<f32>, surface: bool) -> f32 {
    let offset = world + n * scene.texel[c] * 1.8 + scene.sun_dir.xyz * scene.texel[c] * 0.6;
    let p = scene.cascades[c] * vec4<f32>(offset, 1.0);
    if (p.z >= 1.0) {
        return 1.0;
    }
    var uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    // (Of the atlas: half a tile's.)
    let texel = scene.shadow.x;
    uv = clamp(uv, vec2<f32>(texel * 6.0), vec2<f32>(1.0 - texel * 6.0));
    let base = (vec2<f32>(f32(c % 2), f32(c / 2)) + uv) * 0.5;
    if (surface) {
        return surface_shadow(c, base, p.z, n);
    }
    return tent_shadow(base, p.z);
}

// How lit the place `base` of the atlas is at `depth`: the depths compared over five texels each way,
// weighed by a tent centred on the point itself, in nine of the hardware's bilinear comparisons
// (Castaño, "Shadow Mapping Summary", 2013). The tent rises to its middle and falls from it at every
// place between texels, so an edge fades evenly, and it is wider than the sun's own half degree
// blurs an edge for any caster nearer than some 15 m in the finest cascade.
fn tent_shadow(base: vec2<f32>, depth: f32) -> f32 {
    let texel = scene.shadow.x;
    let at = base / texel;
    // The corner between texels nearest the point, and how far the point lies past the middle of the
    // texel before that corner.
    let corner = floor(at + 0.5);
    let s = at + 0.5 - corner;
    let weights = array<vec2<f32>, 3>(4.0 - 3.0 * s, vec2<f32>(7.0), 1.0 + 3.0 * s);
    let offsets = array<vec2<f32>, 3>(
        (3.0 - 2.0 * s) / weights[0] - 2.5,
        (3.0 + s) / 7.0 - 0.5,
        s / weights[2] + 1.5,
    );
    var sum = 0.0;
    for (var y = 0; y < 3; y = y + 1) {
        for (var x = 0; x < 3; x = x + 1) {
            let tap = (corner + vec2<f32>(offsets[x].x, offsets[y].y)) * texel;
            sum = sum + weights[x].x * weights[y].y * textureSampleCompareLevel(shadow_map, shadow_sampler, tap, depth);
        }
    }
    return sum / 144.0;
}

fn map_shadow(world: vec3<f32>, n: vec3<f32>, distance: f32, surface: bool) -> f32 {
    if (scene.sun_dir.w < 0.5 || distance >= scene.shadow.w) {
        return 1.0;
    }
    let count = i32(scene.shadow.y);
    var c = count - 1;
    for (var i = count - 1; i >= 0; i = i - 1) {
        if (distance < scene.splits[i]) {
            c = i;
        }
    }
    var s = cascade_lookup(c, world, n, surface);
    let end = scene.splits[c];
    let start = select(0.0, scene.splits[max(c - 1, 0)], c > 0);
    let blend = smoothstep(end - (end - start) * 0.15, end, distance);
    if (blend > 0.0 && c + 1 < count) {
        s = mix(s, cascade_lookup(c + 1, world, n, surface), blend);
    }
    let fade = smoothstep(scene.shadow.z, scene.shadow.w, distance);
    return mix(s, 1.0, fade);
}
