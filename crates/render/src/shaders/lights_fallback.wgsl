// Local lights at `Fallback`: the steady few in the scene uniform (lights.rs `Steady`), without
// shadows. Follows common.wgsl, whose `shade_surface` and `veil_light` read them.

// Every local light's direct light on surface `s` at `world`, seen from direction `v`.
fn point_lights(s: Surface, world: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    var color = vec3<f32>(0.0);
    let count = i32(scene.point_info.x);
    for (var i = 0; i < FALLBACK_LIGHTS; i = i + 1) {
        if (i >= count) {
            break;
        }
        let a = light_at(scene.points[i], world);
        if (max(a.irradiance.r, max(a.irradiance.g, a.irradiance.b)) > 0.0 && !unlit_from(s, a.l)) {
            color = color + direct_light(s, v, a.l, a.irradiance, 1.0);
        }
    }
    return color;
}

// Diffuse irradiance / π from every local light at `world` on a surface facing `n` (wrapped a
// little, for soft things: grass, smoke). Multiply by albedo.
fn point_diffuse(world: vec3<f32>, n: vec3<f32>, wrap: f32) -> vec3<f32> {
    var light = vec3<f32>(0.0);
    let count = i32(scene.point_info.x);
    for (var i = 0; i < FALLBACK_LIGHTS; i = i + 1) {
        if (i >= count) {
            break;
        }
        let a = light_at(scene.points[i], world);
        let n_l = clamp((dot(n, a.l) + wrap) / (1.0 + wrap), 0.0, 1.0);
        light = light + a.irradiance * n_l;
    }
    return light / PI;
}

// Every local light at `world` gathered as one (`Gathered`): once a vertex, for soft things lit
// as a whole.
fn point_gathered(world: vec3<f32>) -> Gathered {
    var g = Gathered(vec3<f32>(0.0), vec3<f32>(0.0));
    var total = 0.0;
    let count = i32(scene.point_info.x);
    for (var i = 0; i < FALLBACK_LIGHTS; i = i + 1) {
        if (i >= count) {
            break;
        }
        g = gather(g, &total, light_at(scene.points[i], world));
    }
    return Gathered(g.light / PI, g.way / max(total, 1e-6));
}
