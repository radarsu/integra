// What is overhead (light/weather.blood): the depth of the topmost opaque surface over each point near the
// camera, seen from above. Read with `shadow_sampler`.
@group(0) @binding(6) var shelter_map: texture_depth_2d;

// How much of the sky `world` sees from above (1: open, 0: under a roof, a platform, a crown),
// softened over a few texels; beyond the map, open. `lift` metres of bias up from the point.
fn shelter_open(world: vec3<f32>, lift: f32) -> f32 {
    if (scene.weather2.y < 0.5) {
        return 1.0;
    }
    let p = scene.shelter * vec4<f32>(world + vec3<f32>(0.0, lift, 0.0), 1.0);
    let edge = max(abs(p.x), abs(p.y));
    if (edge >= 0.98 || p.z <= 0.0 || p.z >= 1.0) {
        return 1.0;
    }
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    let texel = scene.weather2.z;
    var sum = 0.0;
    for (var k = 0; k < 4; k = k + 1) {
        let o = vec2<f32>(f32(k % 2) - 0.5, f32(k / 2) - 0.5) * texel * 1.5;
        sum = sum + textureSampleCompareLevel(shelter_map, shadow_sampler, uv + o, p.z);
    }
    // Towards the map's rim, open: what lies beyond it is not known.
    return mix(sum * 0.25, 1.0, smoothstep(0.8, 0.98, edge));
}
