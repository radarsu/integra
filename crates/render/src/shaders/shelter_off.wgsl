// No shelter map (no rain or snow falls, `Settings::weather` at 0): everywhere is open to the sky.

fn shelter_open(world: vec3<f32>, lift: f32) -> f32 {
    return 1.0;
}
