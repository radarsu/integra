// Local lights at `Fallback`: the steady few in the scene uniform (light/steady.blood `Steady`), without
// shadows. Follows common.wgsl, whose `shade_surface` and `veil_light` read them.

// The share let through of what effects' lights throw on a point (`effects`: their irradiance there,
// each by its brightest channel, summed), given what its lamps throw there (data/balance.blood
// `EffectLight`): together they add at most so many times the light the place holds, levelling
// off into it, so one faint light is whole and a bright one or a crowd of them a wide soft pool.
fn effect_share(lamps: f32, effects: f32) -> f32 {
    let room = (scene.point_info.z + lamps) * scene.point_info.w;
    return room / max(room + effects, 1e-6);
}

fn brightest(c: vec3<f32>) -> f32 {
    return max(c.r, max(c.g, c.b));
}

// Every local light's direct light on surface `s` at `world`, seen from direction `v`.
fn point_lights(s: Surface, world: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    var color = vec3<f32>(0.0);
    var given = vec3<f32>(0.0);
    var lamps = 0.0;
    var effects = 0.0;
    let count = i32(scene.point_info.x);
    for (var i = 0; i < FALLBACK_LIGHTS; i = i + 1) {
        if (i >= count) {
            break;
        }
        let a = light_at(scene.points[i], world);
        let bright = brightest(a.irradiance);
        if (bright <= 0.0) {
            continue;
        }
        let effect = scene.points[i].extra.z > 0.5;
        lamps = lamps + select(bright, 0.0, effect);
        effects = effects + select(0.0, bright, effect);
        if (!unlit_from(s, a.l)) {
            let c = direct_light(s, v, a.l, a.irradiance, 1.0);
            color = color + select(c, vec3<f32>(0.0), effect);
            given = given + select(vec3<f32>(0.0), c, effect);
        }
    }
    return color + given * effect_share(lamps, effects);
}

// Diffuse irradiance / π from every local light at `world` on a surface facing `n` (wrapped a
// little, for soft things: grass, smoke). Multiply by albedo.
fn point_diffuse(world: vec3<f32>, n: vec3<f32>, wrap: f32) -> vec3<f32> {
    var light = vec3<f32>(0.0);
    var given = vec3<f32>(0.0);
    var lamps = 0.0;
    var effects = 0.0;
    let count = i32(scene.point_info.x);
    for (var i = 0; i < FALLBACK_LIGHTS; i = i + 1) {
        if (i >= count) {
            break;
        }
        let a = light_at(scene.points[i], world);
        let effect = scene.points[i].extra.z > 0.5;
        let n_l = clamp((dot(n, a.l) + wrap) / (1.0 + wrap), 0.0, 1.0);
        let bright = brightest(a.irradiance);
        lamps = lamps + select(bright, 0.0, effect);
        effects = effects + select(0.0, bright, effect);
        light = light + select(a.irradiance * n_l, vec3<f32>(0.0), effect);
        given = given + select(vec3<f32>(0.0), a.irradiance * n_l, effect);
    }
    return (light + given * effect_share(lamps, effects)) / PI;
}

// Every local light at `world` gathered as one (`Gathered`): once a vertex, for soft things lit
// as a whole.
fn point_gathered(world: vec3<f32>) -> Gathered {
    var g = Gathered(vec3<f32>(0.0), vec3<f32>(0.0));
    var given = Gathered(vec3<f32>(0.0), vec3<f32>(0.0));
    var total = 0.0;
    var given_total = 0.0;
    var lamps = 0.0;
    var effects = 0.0;
    let count = i32(scene.point_info.x);
    for (var i = 0; i < FALLBACK_LIGHTS; i = i + 1) {
        if (i >= count) {
            break;
        }
        let l = scene.points[i];
        let a = light_at(l, world);
        if (l.extra.z > 0.5) {
            effects = effects + brightest(a.irradiance);
            given = gather(given, &given_total, a);
        } else {
            lamps = lamps + brightest(a.irradiance);
            g = gather(g, &total, a);
        }
    }
    let share = effect_share(lamps, effects);
    return Gathered(
        (g.light + given.light * share) / PI,
        (g.way + given.way * share) / max(total + given_total * share, 1e-6),
    );
}

// As `point_gathered`, on a surface facing `n`: this tier's lights cast no shadows.
fn point_gathered_on(world: vec3<f32>, n: vec3<f32>) -> Gathered {
    return point_gathered(world);
}
