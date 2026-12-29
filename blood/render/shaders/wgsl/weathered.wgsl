// Surface `s` at `world` as the weather leaves it: wet (darker where `porous`, glossy, pooling on
// the flat, streaking on what stands up, ringing with the rain in its pools) and snowed on (where
// it faces up and `holds`: 1 for ground and stone, less for bark), as far as it sees the sky.
fn weathered(s_in: Surface, world: vec3<f32>, porous: f32, holds: f32) -> Surface {
    var s = s_in;
    let wetness = scene.weather.z;
    let cover = scene.weather.w * holds;
    if (wetness <= 0.0 && cover <= 0.0) {
        return s;
    }
    let open = sky_exposure(world, s.geometric);
    let up = clamp(s.geometric.y, -1.0, 1.0);
    if (wetness > 0.0) {
        // Rain lands on what faces up, runs down what stands, and drives a little under eaves.
        let wet = wetness * open * mix(0.55, 1.0, clamp(up, 0.0, 1.0));
        let standing = 1.0 - abs(up);
        let streak = noise(vec2<f32>(world.x * 3.1 + world.z * 2.7, world.y * 0.4)) * 0.5 + 0.5;
        s.base = s.base * (1.0 - wet * porous * (0.42 + 0.22 * standing * streak));
        // Water in the pores turns it glossier; on the flat it pools into mirrors.
        let flat_ground = smoothstep(0.86, 0.97, up);
        let pools = smoothstep(0.52, 0.72, fbm(world.xz * 0.45 + vec2<f32>(2.3, 7.1), 3) * 0.5 + 0.5);
        let pool = wet * flat_ground * pools;
        s.roughness = mix(s.roughness, s.roughness * 0.55, wet);
        s.roughness = mix(s.roughness, 0.04, pool);
        s.base = s.base * (1.0 - 0.35 * pool);
        s.metalness = s.metalness * (1.0 - pool);
        if (scene.weather.x > 0.0) {
            let rings = rain_rings(world.xz, scene.wind.z) * scene.weather.x * pool;
            s.n = normalize(mix(s.n, s.geometric, pool) + vec3<f32>(-rings.x, 0.0, -rings.y) * 0.2);
        } else {
            s.n = normalize(mix(s.n, s.geometric, pool * 0.8));
        }
    }
    if (cover > 0.0) {
        // Snow lies where it faces up; the line it ends on is ragged, drifting deeper in hollows.
        let drift = fbm(world.xz * 1.7 + vec2<f32>(world.y * 0.3, 4.1), 3);
        let lie = smoothstep(0.42, 0.8, up + drift * 0.18);
        let amount = smoothstep(0.3, 0.62, cover * open * lie + drift * 0.25);
        s.base = mix(s.base, SNOW_ALBEDO * (0.96 + 0.06 * drift), amount);
        s.roughness = mix(s.roughness, 0.72, amount);
        s.metalness = s.metalness * (1.0 - amount);
        s.n = normalize(mix(s.n, normalize(s.geometric + vec3<f32>(0.0, 0.6, 0.0)), amount * 0.7));
        s.occlusion = mix(s.occlusion, 1.0, amount * 0.6);
        s.sheen = s.sheen * (1.0 - amount);
        // Glints: the odd crystal facing just right, near enough to make out.
        let v = normalize(view.eye.xyz - world);
        let near = 1.0 - smoothstep(6.0, 22.0, length(view.eye.xyz - world));
        let cell = vec2<i32>(floor(world.xz * 34.0 + world.y * 13.0));
        let facet = normalize(vec3<f32>(hash2(cell) - 0.5, 1.4, hash2(cell + vec2<i32>(17, 3)) - 0.5));
        let h = normalize(scene.sun_dir.xyz + v);
        let glint = pow(clamp(dot(facet, h), 0.0, 1.0), 900.0) * step(0.8, hash2(cell + vec2<i32>(5, 41)));
        s.emissive = s.emissive * (1.0 - amount) + scene.sun_color.rgb * glint * amount * near * 0.6;
    }
    return s;
}
