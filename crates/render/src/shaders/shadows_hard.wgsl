// Every shadow on a surface filtered alike (`Settings::soft_shadows` off).

fn surface_shadow(c: i32, base: vec2<f32>, depth: f32, n: vec3<f32>) -> f32 {
    return tent_shadow(base, depth);
}
