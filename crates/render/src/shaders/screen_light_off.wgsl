// No light on screen (`Settings::bounce` and `Settings::surface_reflections` off): the occlusion
// target alone (binding 4), and surfaces lit by the sky, the probes and the lamps.

@group(0) @binding(4) var ao_map: texture_2d<f32>;

fn occlusion_size() -> vec2<i32> {
    return vec2<i32>(textureDimensions(ao_map));
}

fn occlusion_texel(at: vec2<i32>) -> vec4<f32> {
    return textureLoad(ao_map, at, 0);
}

fn screen_bounce(world: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(0.0);
}

fn screen_reflection(world: vec3<f32>, n: vec3<f32>, r: vec3<f32>, roughness: f32, weight: f32) -> vec4<f32> {
    return vec4<f32>(0.0);
}
