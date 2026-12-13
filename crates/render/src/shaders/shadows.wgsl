// The sun's cascaded shadow maps (shadow.rs), while `Settings::shadows` is on.

@group(0) @binding(2) var shadow_map: texture_depth_2d;

fn cascade_lookup(c: i32, world: vec3<f32>, n: vec3<f32>) -> f32 {
    let offset = world + n * scene.texel[c] * 1.8 + scene.sun_dir.xyz * scene.texel[c] * 0.6;
    let p = scene.cascades[c] * vec4<f32>(offset, 1.0);
    var uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    let texel = scene.shadow.x;
    uv = clamp(uv, vec2<f32>(texel * 5.0), vec2<f32>(1.0 - texel * 5.0));
    let tile = vec2<f32>(f32(c % 2), f32(c / 2)) * 0.5;
    let base = tile + uv * 0.5;
    let depth = p.z;
    if (depth >= 1.0) {
        return 1.0;
    }
    // 3×3 taps of the hardware's bilinear comparison, tent-weighted: a soft 4×4-texel footprint.
    var sum = 0.0;
    var weight = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let w = (2.0 - abs(f32(x))) * (2.0 - abs(f32(y)));
            let at = base + vec2<f32>(f32(x), f32(y)) * texel * 1.25;
            sum = sum + w * textureSampleCompareLevel(shadow_map, shadow_sampler, at, depth);
            weight = weight + w;
        }
    }
    return sum / weight;
}

fn map_shadow(world: vec3<f32>, n: vec3<f32>, distance: f32) -> f32 {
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
    var s = cascade_lookup(c, world, n);
    let end = scene.splits[c];
    let start = select(0.0, scene.splits[max(c - 1, 0)], c > 0);
    let blend = smoothstep(end - (end - start) * 0.15, end, distance);
    if (blend > 0.0 && c + 1 < count) {
        s = mix(s, cascade_lookup(c + 1, world, n), blend);
    }
    let fade = smoothstep(scene.shadow.z, scene.shadow.w, distance);
    return mix(s, 1.0, fade);
}
