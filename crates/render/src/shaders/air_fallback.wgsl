// `Fallback`'s side of the atmosphere: nothing is bound, and `air_drawn` (common.wgsl) is false at
// this tier, so the sky and the air stay analytic. These stand-ins only let common.wgsl name the
// functions air_high.wgsl gives `High` (air.wgsl, the model itself, is in every module).

fn panorama_sky(d: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(0.0);
}

fn environment_light(r: vec3<f32>, roughness: f32) -> vec3<f32> {
    return vec3<f32>(0.0);
}

fn air_sky(d: vec3<f32>, disc: bool) -> vec3<f32> {
    return vec3<f32>(0.0);
}

fn air_fog(color: vec3<f32>, world: vec3<f32>, to: vec3<f32>, dist: f32) -> Fog {
    return Fog(color, 1.0);
}

fn air_cloud_light(altitude: f32) -> vec4<f32> {
    return vec4<f32>(scene.sun_color.rgb, 1.0);
}

fn air_through_sky(color: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    return color;
}

fn air_transmittance(r: f32, mu: f32) -> vec3<f32> {
    return vec3<f32>(1.0);
}
