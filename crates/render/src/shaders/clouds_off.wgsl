// No clouds (`CloudDetail::Off`): the sky alone (with a storm's deck, which is the weather's and
// costs little: storm.wgsl), the sun and the sky's light unshaded.

fn sky_with_clouds(d: vec3<f32>, disc: bool, steps: i32) -> vec3<f32> {
    return storm_over(storm_deck(d, 3), sky_radiance(d, disc));
}

// The same without the sun's disc or a lightning flash (environment.wgsl).
fn sky_with_clouds_steady(d: vec3<f32>, steps: i32) -> vec3<f32> {
    return storm_over(storm_deck(d, 3), sky_radiance_steady(d, false));
}

fn cloud_shadow(world: vec3<f32>) -> f32 {
    return 1.0;
}

fn cloud_ambient(world: vec3<f32>) -> f32 {
    return 1.0;
}
