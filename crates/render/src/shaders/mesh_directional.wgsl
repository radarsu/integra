// Only the interpolants the dielectric uses. The general MeshOut also carries
// vegetation, dissolves and emissive debris. Plain vertices can sway in the wind.
struct PlainOut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) material: vec2<f32>,
};

@vertex
fn vs_plain(raw: MeshIn) -> PlainOut {
    let v = mesh_in(raw);
    let world = mesh_world(v);
    let normal = normalize(mat3x3<f32>(v.m0.xyz, v.m1.xyz, v.m2.xyz) * v.normal);
    let material = vec2<f32>(clamp(v.tint.a, 0.0, 1.0), v.occlusion_sway.x);
    return PlainOut(view.view_proj * vec4<f32>(world, 1.0), world, normal, v.color * v.tint.rgb, material);
}

@vertex
fn vs_plain_merged(raw: MergedPlainIn) -> PlainOut {
    let v = merged_plain_in(raw);
    let material = vec2<f32>(clamp(v.occlusion_gloss.y, 0.0, 1.0), v.occlusion_gloss.x);
    return PlainOut(view.view_proj * vec4<f32>(v.position, 1.0), v.position, normalize(v.normal), v.color, material);
}

// The clear pass for a plain dielectric lit by directional lights and the sky.
// SceneUniform::clear_surface excludes atmosphere, fog, shadows, rain, snow and
// screen AO. This variant has neither local lights nor probes. Keep the same
// BRDF, baked occlusion, sharp sky (including panoramas) and diffuse sky as
// shade_surface. Flat grades inline and uses the ordinary clear pass instead.
@fragment
fn fs_mesh_directional(in: PlainOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let roughness = specular_aa(n, gloss_roughness(in.material.x));
    let occlusion = in.material.y;
    let s = base_surface(in.color, n, n, roughness, occlusion);
    let v = normalize(view.eye.xyz - in.world);
    let n_v = clamp(abs(dot(n, v)), 1e-4, 1.0);
    var color = direct_light(s, v, scene.sun_dir.xyz, scene.sun_color.rgb, 1.0);
    for (var i = 0; i < min(i32(scene.zenith.w), 3); i++) {
        color = color + direct_light(s, v, scene.light_dir[i].xyz, scene.light_color[i].rgb, 1.0);
    }
    color = color + in.color * under_the_surface(specular_albedo(roughness, n_v)) * sh_irradiance(n) * occlusion;
    let r = reflected_way(n, reflect(-v, n), roughness);
    let horizon = clamp(1.0 + dot(r, n), 0.0, 1.0);
    let spec_occlusion = clamp(pow(n_v + occlusion, exp2(-16.0 * roughness - 1.0)) - 1.0 + occlusion, 0.0, 1.0);
    var sky = sh_irradiance(r);
    if (roughness < 0.75) {
        var sharp: vec3<f32>;
        if (TIER == TIER_HIGH && scene.air.x < 0.0) {
            sharp = panorama_sky(r);
        } else {
            sharp = gradient_sky_steady(r, false) + sky_flash(r);
        }
        sky = mix(sharp, sky, smoothstep(0.0, 0.75, roughness));
    }
    let env = sky * env_brdf(vec3<f32>(0.04), roughness, n_v);
    return encode_hdr(color + env * horizon * horizon * spec_occlusion);
}
