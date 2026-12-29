// Plain meshes with local lighting disabled. The sun, directional fills and
// environment lighting still use the same material and BRDF.
fn point_lights(s: Surface, world: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(0.0);
}

fn point_diffuse(world: vec3<f32>, n: vec3<f32>, wrap: f32) -> vec3<f32> {
    return vec3<f32>(0.0);
}
