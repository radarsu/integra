// No shadow maps (`Settings::shadows` off): the sun reaches everything.

fn map_shadow(world: vec3<f32>, n: vec3<f32>, distance: f32, surface: bool) -> f32 {
    return 1.0;
}
