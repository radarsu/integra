// No decals at `Fallback` (effects/decals.blood): surfaces are drawn as they are, and nothing is bound for
// them.

struct Decaled {
    base: vec3<f32>,
    roughness: f32,
    n: vec3<f32>,
    occlusion: f32,
    emit: vec3<f32>,
};

fn decals_on(base: vec3<f32>, roughness: f32, n: vec3<f32>, geometric: vec3<f32>, world: vec3<f32>, footprint: f32) -> Decaled {
    return Decaled(base, roughness, n, 1.0, vec3<f32>(0.0));
}
